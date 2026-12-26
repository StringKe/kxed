//! 认证事件异步观察管道：登录、令牌签发、认证失败、登出、撤销与限流事件写入有界队列后立即返回，由受管后台任务依序投递给 `AuthPlugin::with_observer` 注册的观察者。

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
pub(crate) mod audit_log;

use kxed_core::audit::{Actor, current_actor, within_actor};
use kxed_core::plugin::{PluginResult, PluginStopToken};
use kxed_core::{AppErr, GuardName, StatusCode, catch_handler_panic};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::mpsc;

/// 事件队列容量上限；满载时丢弃新事件并计入 `kxed_auth_observer_drop_total`，不阻塞认证请求。
pub(crate) const AUTH_EVENT_QUEUE: usize = 1024;

static DROPS: AtomicU64 = AtomicU64::new(0);

/// 单次认证生命周期事件，不含密码、令牌明文、TOTP 验证码、恢复码或记录 ID。
/// `actor` 为事件发生时的 `current_actor()`（模拟登录期间为真实操作者）；用户名不存在的失败与限流中 `subject` 为 `None`。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthEvent {
    /// Cookie 会话登录成功。
    LoggedIn {
        guard: GuardName,
        subject: String,
        tenant: Option<String>,
        remember: bool,
        actor: Actor,
    },
    /// 服务端状态令牌签发成功。
    TokenIssued {
        guard: GuardName,
        subject: String,
        tenant: Option<String>,
        device: String,
        actor: Actor,
    },
    /// 凭据或两步挑战校验失败。
    LoginFailed {
        guard: GuardName,
        subject: Option<String>,
        actor: Actor,
    },
    /// 主动退出会话或撤销当前凭据。
    LoggedOut {
        guard: GuardName,
        subject: String,
        actor: Actor,
    },
    /// `AuthSessions::revoke` 撤销了 `revoked` 条记录（撤销 0 条时不触发）。
    Revoked {
        guard: GuardName,
        subject: String,
        revoked: u64,
        actor: Actor,
    },
    /// 登录或两步验证触发配额限流。
    LoginRateLimited {
        guard: GuardName,
        subject: Option<String>,
        actor: Actor,
    },
    /// 重新生成两步验证恢复码（旧恢复码已作废，事件不含恢复码明文）。
    RecoveryCodesRegenerated {
        guard: GuardName,
        subject: String,
        actor: Actor,
    },
}

impl AuthEvent {
    /// 事件所属的 guard 名称。
    pub fn guard(&self) -> &GuardName {
        match self {
            Self::LoggedIn { guard, .. }
            | Self::TokenIssued { guard, .. }
            | Self::LoginFailed { guard, .. }
            | Self::LoggedOut { guard, .. }
            | Self::Revoked { guard, .. }
            | Self::LoginRateLimited { guard, .. }
            | Self::RecoveryCodesRegenerated { guard, .. } => guard,
        }
    }

    /// 事件关联的账户标识；未知用户名的失败或限流事件返回 `None`。
    pub fn subject(&self) -> Option<&str> {
        match self {
            Self::LoggedIn { subject, .. }
            | Self::TokenIssued { subject, .. }
            | Self::LoggedOut { subject, .. }
            | Self::Revoked { subject, .. }
            | Self::RecoveryCodesRegenerated { subject, .. } => Some(subject),
            Self::LoginFailed { subject, .. } | Self::LoginRateLimited { subject, .. } => {
                subject.as_deref()
            }
        }
    }

    /// 事件发生时的审计操作者。
    pub fn actor(&self) -> &Actor {
        match self {
            Self::LoggedIn { actor, .. }
            | Self::TokenIssued { actor, .. }
            | Self::LoginFailed { actor, .. }
            | Self::LoggedOut { actor, .. }
            | Self::Revoked { actor, .. }
            | Self::LoginRateLimited { actor, .. }
            | Self::RecoveryCodesRegenerated { actor, .. } => actor,
        }
    }

    /// 审计日志记录的稳定动作名称（不超过 32 字节）。
    pub fn action(&self) -> &'static str {
        match self {
            Self::LoggedIn { .. } => "login",
            Self::TokenIssued { .. } => "token_issued",
            Self::LoginFailed { .. } => "login_failed",
            Self::LoggedOut { .. } => "logout",
            Self::Revoked { .. } => "revoke",
            Self::LoginRateLimited { .. } => "login_rate_limited",
            Self::RecoveryCodesRegenerated { .. } => "recovery_codes_regenerated",
        }
    }
}

/// 异步认证事件观察者契约；返回错误或 panic 时仅记录告警，不重试也不中止分发任务。
pub trait AuthObserver: Send + Sync + 'static {
    /// 处理单条认证事件。
    fn observe(&self, event: &AuthEvent) -> impl Future<Output = Result<(), AppErr>> + Send;
}

impl<O: AuthObserver> AuthObserver for Arc<O> {
    fn observe(&self, event: &AuthEvent) -> impl Future<Output = Result<(), AppErr>> + Send {
        AuthObserver::observe(&**self, event)
    }
}

type ObserveFuture<'a> = Pin<Box<dyn Future<Output = Result<(), AppErr>> + Send + 'a>>;

pub(crate) trait ErasedObserver: Send + Sync + 'static {
    fn observe<'a>(&'a self, event: &'a AuthEvent) -> ObserveFuture<'a>;
}

impl<O: AuthObserver> ErasedObserver for O {
    fn observe<'a>(&'a self, event: &'a AuthEvent) -> ObserveFuture<'a> {
        Box::pin(AuthObserver::observe(self, event))
    }
}

pub(crate) type SharedObserver = Arc<dyn ErasedObserver>;

#[derive(Clone, Default)]
pub(crate) struct AuthEvents(Option<mpsc::Sender<AuthEvent>>);

impl std::fmt::Debug for AuthEvents {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(if self.0.is_some() {
            "AuthEvents(observed)"
        } else {
            "AuthEvents(none)"
        })
    }
}

impl AuthEvents {
    pub(crate) fn emit(&self, event: impl FnOnce(Actor) -> AuthEvent) {
        let Some(sender) = &self.0 else {
            return;
        };
        if sender.try_send(event(current_actor())).is_err() {
            DROPS.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// 401 归类为凭据失败，429 归类为配额限流，存储故障等其他状态不产生认证结论事件。
    pub(crate) fn rejected(&self, guard: &GuardName, error: &AppErr, subject: Option<&str>) {
        let subject = subject.map(str::to_owned);
        let guard = guard.clone();
        match error.status() {
            StatusCode::UNAUTHORIZED => self.emit(|actor| AuthEvent::LoginFailed {
                guard,
                subject,
                actor,
            }),
            StatusCode::TOO_MANY_REQUESTS => self.emit(|actor| AuthEvent::LoginRateLimited {
                guard,
                subject,
                actor,
            }),
            _ => {}
        }
    }
}

pub(crate) fn drop_total() -> u64 {
    DROPS.load(Ordering::Relaxed)
}

pub(crate) fn channel(
    observers: &[SharedObserver],
) -> (AuthEvents, Option<mpsc::Receiver<AuthEvent>>) {
    if observers.is_empty() {
        return (AuthEvents::default(), None);
    }
    let (sender, receiver) = mpsc::channel(AUTH_EVENT_QUEUE);
    (AuthEvents(Some(sender)), Some(receiver))
}

/// 在每个事件绑定的 `actor` 作用域内按注册顺序调用观察者；停机信号到达时立即退出并丢弃队列剩余事件。
pub(crate) async fn dispatch(
    observers: Vec<SharedObserver>,
    mut events: mpsc::Receiver<AuthEvent>,
    stop: PluginStopToken,
) -> PluginResult {
    loop {
        let event = tokio::select! {
            biased;
            _ = stop.cancelled() => return Ok(()),
            event = events.recv() => event,
        };
        let Some(event) = event else {
            return Ok(());
        };
        for observer in &observers {
            let observed = within_actor(event.actor().clone(), observer.observe(&event));
            // 捕获观察者 panic，避免受管任务异常退出导致插件健康度降级。
            let observed = catch_handler_panic(("callback", "auth-observer"), observed);
            let result = tokio::select! {
                biased;
                _ = stop.cancelled() => return Ok(()),
                result = observed => result,
            };
            let result = match result {
                Ok(result) => result,
                Err(panic) => {
                    tracing::error!(
                        target: "kxed::auth",
                        action = event.action(),
                        guard = %event.guard(),
                        location = panic.location.as_deref().unwrap_or_default(),
                        "auth observer panicked"
                    );
                    continue;
                }
            };
            if let Err(error) = result {
                tracing::warn!(
                    target: "kxed::auth",
                    action = event.action(),
                    guard = %event.guard(),
                    code = error.code().unwrap_or_default(),
                    %error,
                    "auth observer failed"
                );
            }
        }
    }
}
