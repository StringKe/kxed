use super::rejection::Echo;
#[cfg(feature = "auth")]
use kxed_core::AppCtxAccess as _;
use kxed_core::{AppErr, Identity, Ws};
use kxed_livecell::{LivecellRuntime, Viewer};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(super) async fn authorize(
    socket: &Ws,
    runtime: &LivecellRuntime,
    viewer: &Viewer,
    echo: Echo<'_>,
) -> Result<(), AppErr> {
    refuse(socket, runtime, echo, check(socket, viewer, false).await).await
}

pub(super) async fn activity(
    socket: &Ws,
    runtime: &LivecellRuntime,
    viewer: &Viewer,
    echo: Echo<'_>,
) -> Result<(), AppErr> {
    refuse(socket, runtime, echo, check(socket, viewer, true).await).await
}

/// push 路径复查认证存储的最小间隔。每条 push 对每个订阅连接各查一次存储，高频 topic 会把存储压成热点；
/// 间隔内只做本地的过期检查，撤销最迟在下一个间隔或 keepalive 复查时生效。
const PUSH_REVALIDATE_INTERVAL: Duration = Duration::from_secs(1);

/// 一条连接上次复查认证存储的时刻。
#[derive(Default)]
pub(super) struct PushGate {
    last: Option<Instant>,
}

impl PushGate {
    /// 距上次复查不足 `interval` 返回 false，否则记下 `now` 并返回 true。
    fn due(&mut self, now: Instant, interval: Duration) -> bool {
        match self.last {
            Some(last) if now.saturating_duration_since(last) < interval => false,
            _ => {
                self.last = Some(now);
                true
            }
        }
    }

    /// 其他路径已复查过存储，间隔从此刻重新计。
    pub(super) fn mark(&mut self) {
        self.last = Some(Instant::now());
    }
}

/// push 与 lag 回执共用：到期才查存储，否则只查本地过期。
pub(super) async fn authorize_push(
    socket: &Ws,
    runtime: &LivecellRuntime,
    viewer: &Viewer,
    echo: Echo<'_>,
    gate: &mut PushGate,
) -> Result<(), AppErr> {
    if gate.due(Instant::now(), PUSH_REVALIDATE_INTERVAL) {
        return authorize(socket, runtime, viewer, echo).await;
    }
    let local = ensure_unexpired(identity(socket, viewer).as_deref());
    refuse(socket, runtime, echo, local).await
}

/// 认证失效先写一条 unauthorized 回执再关闭；认证存储不可用（503）仍按断线处理，浏览器退避重连。
async fn refuse(
    socket: &Ws,
    runtime: &LivecellRuntime,
    echo: Echo<'_>,
    result: Result<(), AppErr>,
) -> Result<(), AppErr> {
    if let Err(error) = &result {
        if error.status() == axum::http::StatusCode::UNAUTHORIZED {
            let _ = super::chunks::send_body(socket, runtime, &echo.unauthorized()).await;
        }
    }
    result
}

/// 复查页面所属 guard 的身份，而不是升级请求的 primary 身份。
fn identity(socket: &Ws, viewer: &Viewer) -> Option<Arc<Identity>> {
    match viewer.guard() {
        Some(guard) => socket.identity_for(guard),
        None => socket.identity(),
    }
}

fn ensure_unexpired(identity: Option<&Identity>) -> Result<(), AppErr> {
    if identity.is_some_and(|identity| identity.is_expired_at(std::time::SystemTime::now())) {
        return Err(AppErr::new(
            axum::http::StatusCode::UNAUTHORIZED,
            "Authentication expired",
        )
        .with_code("unauthorized"));
    }
    Ok(())
}

async fn check(socket: &Ws, viewer: &Viewer, activity: bool) -> Result<(), AppErr> {
    let identity = identity(socket, viewer);
    ensure_unexpired(identity.as_deref())?;
    #[cfg(feature = "auth")]
    if let Some(identity) = identity.filter(|identity| identity.auth_session().is_some()) {
        let guards = socket
            .state::<kxed_plugin_auth::AuthGuards>()
            .ok_or_else(unavailable)?;
        let auth = guards
            .get(identity.guard().as_str())
            .ok_or_else(unavailable)?;
        let result = if activity {
            auth.record_activity(identity.as_ref()).await
        } else {
            auth.validate_identity(identity.as_ref()).await
        };
        match result {
            Ok(true) => {}
            Ok(false) => {
                return Err(AppErr::new(
                    axum::http::StatusCode::UNAUTHORIZED,
                    "Authentication session expired",
                )
                .with_code("unauthorized"))
            }
            Err(_) => return Err(unavailable()),
        }
    }
    #[cfg(not(feature = "auth"))]
    let _ = (identity, activity);
    Ok(())
}

#[cfg(feature = "auth")]
fn unavailable() -> AppErr {
    AppErr::new(
        axum::http::StatusCode::SERVICE_UNAVAILABLE,
        "Authentication service unavailable",
    )
    .with_code("authentication_unavailable")
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTERVAL: Duration = Duration::from_secs(1);

    #[test]
    fn a_burst_of_pushes_reaches_the_auth_store_once_per_interval() {
        let mut gate = PushGate::default();
        let start = Instant::now();
        let reached = (0..100)
            .filter(|step| gate.due(start + Duration::from_millis(step * 5), INTERVAL))
            .count();
        assert_eq!(
            reached, 1,
            "100 pushes inside 500ms cost one store round trip"
        );
        assert!(
            gate.due(start + INTERVAL, INTERVAL),
            "the next interval revalidates again"
        );
        assert!(!gate.due(start + INTERVAL + Duration::from_millis(1), INTERVAL));
    }

    #[test]
    fn a_keepalive_revalidation_restarts_the_interval() {
        let mut gate = PushGate::default();
        gate.mark();
        assert!(!gate.due(Instant::now(), INTERVAL));
    }
}
