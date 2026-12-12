//! SSE 推送流的身份复查：复用 `kxed_core::stream_guard::Credential`，与 WS 保持同一套会话吊销与过期语义。

use super::writer::SseWriter;
use axum::http::StatusCode;
use kxed_core::auth::IdentityRevalidation;
use kxed_core::stream_guard::Credential;
use kxed_core::{AppCtx, AppErr, Identity};
use kxed_livecell::Viewer;
use std::sync::Arc;

/// 会话过期或被吊销时向 SSE 流发出的终止事件名，与 `kxed::http::sse::UNAUTHORIZED_EVENT` 对齐。
pub(crate) const UNAUTHORIZED_EVENT: &str = "kxed.unauthorized";

pub(crate) enum AccessOutcome {
    Authorized,
    Unauthorized,
    Unavailable,
}

/// 一条 SSE 流的身份复查器；匿名页面没有凭据，不复查。
pub(crate) struct SseAccess(Option<Credential>);

impl SseAccess {
    pub(crate) fn new(ctx: &AppCtx, viewer: &Viewer) -> Self {
        let revalidation = ctx.state::<IdentityRevalidation>();
        Self(
            identity_for(ctx, viewer)
                .map(|who| Credential::with_revalidation(who, revalidation.clone())),
        )
    }

    /// 握手与周期复查：不走活动续期，直接检查凭据是否被吊销或过期。
    pub(crate) async fn refresh(&mut self) -> Result<(), AppErr> {
        match &mut self.0 {
            Some(credential) => credential.refresh().await,
            None => Ok(()),
        }
    }

    /// 推送或心跳前复查：若返回 401，立即发 `event: kxed.unauthorized` 通知客户端停连。
    pub(crate) async fn authorize(&mut self, writer: &SseWriter, page: &str) -> AccessOutcome {
        match self.refresh().await {
            Ok(()) => AccessOutcome::Authorized,
            Err(error) => {
                let status = error.status();
                tracing::warn!(
                    target: "kxed::livecell",
                    page = %page,
                    status = status.as_u16(),
                    error = %error,
                    "livecell sse access rejected"
                );
                if status == StatusCode::UNAUTHORIZED {
                    let _ = writer.send_event(UNAUTHORIZED_EVENT, "unauthorized").await;
                    AccessOutcome::Unauthorized
                } else {
                    AccessOutcome::Unavailable
                }
            }
        }
    }
}

/// 复查页面所属 guard 的身份，而不是请求的 primary 身份。
pub(crate) fn identity_for(ctx: &AppCtx, viewer: &Viewer) -> Option<Arc<Identity>> {
    match viewer.guard() {
        Some(guard) => ctx.identity_of(guard),
        None => ctx.identity(),
    }
}
