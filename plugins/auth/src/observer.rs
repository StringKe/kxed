//! 认证事件：登录、签发、失败、登出、撤销与限流经 `AuthPlugin::with_observer` 登记的观察者异步交给应用，
//! 写审计表、发通知或计数都在观察者里做。事件进一个有界队列后立即返回，观察者再慢也不拖住登录。

use kxed_core::audit::{current_actor, within_actor, Actor};
use kxed_core::plugin::{PluginResult, PluginStopToken};
use kxed_core::{catch_handler_panic, AppErr, GuardName, StatusCode};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;

/// 队列满了丢弃新事件并计入 `kxed_auth_observer_drop_total`，登录与撤销不等观察者。
pub(crate) const AUTH_EVENT_QUEUE: usize = 1024;

static DROPS: AtomicU64 = AtomicU64::new(0);

/// 一次认证结果。不含密码、token 原文、TOTP 码、恢复码与认证记录 id；`actor` 是发生时的 `current_actor()`，
/// 模拟登录期间是真实操作者。`subject` 是账户 id，用户名不存在的失败与限流里是 `None`。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthEvent {
    LoggedIn {
        guard: GuardName,
        subject: String,
        tenant: Option<String>,
        remember: bool,
        actor: Actor,
    },
    TokenIssued {
        guard: GuardName,
        subject: String,
        tenant: Option<String>,
        device: String,
        actor: Actor,
    },
    LoginFailed {
        guard: GuardName,
        subject: Option<String>,
        actor: Actor,
    },
    LoggedOut {
        guard: GuardName,
        subject: String,
        actor: Actor,
    },
    /// `AuthSessions::revoke` 撤销了 `revoked` 条记录，撤销 0 条不发。
    Revoked {
        guard: GuardName,
        subject: String,
        revoked: u64,
        actor: Actor,
    },
    LoginRateLimited {
        guard: GuardName,
        subject: Option<String>,
        actor: Actor,
    },
}

impl AuthEvent {
    pub fn guard(&self) -> &GuardName {
        match self {
            Self::LoggedIn { guard, .. }
            | Self::TokenIssued { guard, .. }
            | Self::LoginFailed { guard, .. }
            | Self::LoggedOut { guard, .. }
            | Self::Revoked { guard, .. }
            | Self::LoginRateLimited { guard, .. } => guard,
        }
    }

    pub fn subject(&self) -> Option<&str> {
        match self {
            Self::LoggedIn { subject, .. }
            | Self::TokenIssued { subject, .. }
            | Self::LoggedOut { subject, .. }
            | Self::Revoked { subject, .. } => Some(subject),
            Self::LoginFailed { subject, .. } | Self::LoginRateLimited { subject, .. } => {
                subject.as_deref()
            }
        }
    }

    pub fn actor(&self) -> &Actor {
        match self {
            Self::LoggedIn { actor, .. }
            | Self::TokenIssued { actor, .. }
            | Self::LoginFailed { actor, .. }
            | Self::LoggedOut { actor, .. }
            | Self::Revoked { actor, .. }
            | Self::LoginRateLimited { actor, .. } => actor,
        }
    }

    /// 写审计日志时的动作名，不超过 32 字节。
    pub fn action(&self) -> &'static str {
        match self {
            Self::LoggedIn { .. } => "login",
            Self::TokenIssued { .. } => "token_issued",
            Self::LoginFailed { .. } => "login_failed",
            Self::LoggedOut { .. } => "logout",
            Self::Revoked { .. } => "revoke",
            Self::LoginRateLimited { .. } => "login_rate_limited",
        }
    }
}

/// 应用的认证事件观察者，直接写 `async fn observe`。返回错误只写一条 warn，不重试，事件不回到队列。
pub trait AuthObserver: Send + Sync + 'static {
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

/// 各 guard 的 `AuthSessions` 共用的发送端；没有观察者时什么都不做。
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

    /// 登录与两步验证的失败按响应归类：401 是凭据或挑战不符，429 是额度用尽，其余（存储故障等）不是认证结论，不发事件。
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

/// 没有观察者时不建队列，事件在发送端就不构造。
pub(crate) fn channel(
    observers: &[SharedObserver],
) -> (AuthEvents, Option<mpsc::Receiver<AuthEvent>>) {
    if observers.is_empty() {
        return (AuthEvents::default(), None);
    }
    let (sender, receiver) = mpsc::channel(AUTH_EVENT_QUEUE);
    (AuthEvents(Some(sender)), Some(receiver))
}

/// plugin 受管的分发循环：逐个事件按登记顺序交给观察者，观察者在事件的 `actor` 作用域里运行，
/// 它写的审计列与 `current_actor()` 因此是事件发生时的操作者。停机信号到达时队列里剩下的事件丢弃。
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
            // 应用观察者的 panic 不能结束这个受管 task，否则 plugin 被判不健康、admission 随之关闭。
            let observed = catch_handler_panic("callback", observed);
            let result = tokio::select! {
                biased;
                _ = stop.cancelled() => return Ok(()),
                result = observed => result,
            };
            let result = match result {
                Ok(result) => result,
                Err(panic) => {
                    tracing::warn!(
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
