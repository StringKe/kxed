//! 页面连接的身份复查用 core 的 `stream_guard::Credential`，与 `/_rpc` 的 SSE、Tauri 流同一份判定：推送按 1 秒节流读认证存储，存储连续 3 次不可用才断开，登出与撤销以 401 结束。

use super::rejection::Echo;
use kxed_core::auth::IdentityRevalidation;
use kxed_core::stream_guard::Credential;
use kxed_core::{AppCtxAccess, AppErr, Identity, Ws};
use kxed_livecell::{LivecellRuntime, Viewer};
use std::sync::Arc;

/// 一条连接的复查状态；匿名页面没有凭据，不复查。
pub(super) struct Access(Option<Credential>);

impl Access {
    pub(super) fn new(socket: &Ws, viewer: &Viewer) -> Self {
        let revalidation = socket.state::<IdentityRevalidation>();
        Self(
            identity(socket, viewer)
                .map(|who| Credential::with_revalidation(who, revalidation.clone())),
        )
    }

    /// 连接建立与 keepalive：不看节流直接复查。
    pub(super) async fn authorize(
        &mut self,
        socket: &Ws,
        runtime: &LivecellRuntime,
        echo: Echo<'_>,
    ) -> Result<(), AppErr> {
        let result = match &mut self.0 {
            Some(credential) => credential.refresh().await,
            None => Ok(()),
        };
        refuse(socket, runtime, echo, result).await
    }

    /// 用户事件：同样复查，并延长闲置期限。
    pub(super) async fn activity(
        &mut self,
        socket: &Ws,
        runtime: &LivecellRuntime,
        echo: Echo<'_>,
    ) -> Result<(), AppErr> {
        let result = match &mut self.0 {
            Some(credential) => credential.record_activity().await,
            None => Ok(()),
        };
        refuse(socket, runtime, echo, result).await
    }
}

/// 认证失效先写一条 unauthorized 回执再关闭；认证存储不可用（503）仍按断线处理，浏览器退避重连。
async fn refuse(
    socket: &Ws,
    runtime: &LivecellRuntime,
    echo: Echo<'_>,
    result: Result<(), AppErr>,
) -> Result<(), AppErr> {
    if let Err(error) = &result {
        let status = error.status();
        let reason = match status {
            axum::http::StatusCode::UNAUTHORIZED => "unauthorized",
            axum::http::StatusCode::FORBIDDEN => "forbidden",
            axum::http::StatusCode::SERVICE_UNAVAILABLE => "auth_store_unavailable",
            _ => "auth_rejected",
        };
        tracing::warn!(
            target: "kxed::livecell",
            page = echo.page(),
            status = status.as_u16(),
            reason,
            error = %error,
            "livecell websocket access rejected"
        );
        if status == axum::http::StatusCode::UNAUTHORIZED {
            let _ = super::chunks::send_body(socket, runtime, &echo.unauthorized()).await;
        }
    }
    result
}

/// 复查页面所属 guard 的身份，而不是升级请求的 primary 身份。
pub(crate) fn identity(socket: &Ws, viewer: &Viewer) -> Option<Arc<Identity>> {
    match viewer.guard() {
        Some(guard) => socket.identity_of(guard),
        None => socket.identity(),
    }
}
