use super::rejection::Echo;
use kxed_core::{AppErr, Identity, Ws};
use kxed_livecell::{LivecellRuntime, Viewer};
use std::sync::Arc;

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

async fn check(socket: &Ws, viewer: &Viewer, activity: bool) -> Result<(), AppErr> {
    let identity = identity(socket, viewer);
    if identity
        .as_ref()
        .is_some_and(|identity| identity.is_expired_at(std::time::SystemTime::now()))
    {
        return Err(AppErr::new(
            axum::http::StatusCode::UNAUTHORIZED,
            "Authentication expired",
        ));
    }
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
                ))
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
}
