//! `kxed-runtime::procedure` 自身登记的内置 procedure：`session.current` 与 `upload.begin`。`task.status` 与 `task.cancel` 由 facade 注册：Task 的元数据在 `kxed-runtime::task`，本模块只依赖 `kxed-core`。保留前缀由宏在编译期挡住，应用不能占用。

use crate::procedure::{
    mutation, query, UploadService, UploadTicket, UPLOAD_VERIFIER_NOT_REGISTERED,
};
use kxed_core::utoipa::{self, ToSchema};
use kxed_core::{AppCtx, AppErr, StatusCode};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// 当前身份与授权快照，供 desktop 本机执行复用；不返回 token 本身。
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SessionSnapshot {
    pub guard: String,
    pub subject: String,
    pub tenant: Option<String>,
    pub roles: Vec<String>,
    pub permissions: Vec<String>,
    #[schema(maximum = 9_007_199_254_740_991_u64)]
    pub expires_at_unix_secs: Option<u64>,
}

/// 当前身份、租户与令牌能力快照（不再依赖旧 `Grants` 静态快照）。
#[query(name = "session.current")]
async fn session_current(ctx: &AppCtx) -> Result<SessionSnapshot, AppErr> {
    let identity = ctx.require_identity().await?;
    let auth_ctx = ctx.auth().auth_context();
    Ok(SessionSnapshot {
        guard: identity.guard().as_str().to_owned(),
        subject: identity.subject().to_owned(),
        tenant: identity.tenant().map(ToOwned::to_owned),
        roles: Vec::new(),
        permissions: auth_ctx.token_abilities.into_iter().collect(),
        expires_at_unix_secs: identity
            .expires_at()
            .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|since| since.as_secs()),
    })
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, ToSchema)]
pub struct UploadBegin {
    #[garde(length(chars, min = 1, max = 255))]
    pub name: String,
    /// 字节数；上界是 JS 能精确表示的 2^53 - 1，浏览器与 TS 客户端都能原样传。
    #[garde(range(min = 1, max = MAX_UPLOAD_BYTES))]
    #[schema(maximum = 9_007_199_254_740_991_u64)]
    pub size: u64,
}

const MAX_UPLOAD_BYTES: u64 = (1 << 53) - 1;

/// 签发上传地址与令牌；令牌再作为 `UploadRef` 写进别的 procedure 的 input。
#[mutation(name = "upload.begin")]
async fn upload_begin(ctx: &AppCtx, input: UploadBegin) -> Result<UploadTicket, AppErr> {
    let identity = ctx.require_identity().await?;
    let service = ctx
        .state::<Arc<dyn UploadService>>()
        .ok_or_else(not_registered)?;
    service.begin(&identity, &input.name, input.size).await
}

fn not_registered() -> AppErr {
    AppErr::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "no upload service is registered; enable the Livecell object-store uploads or provide an UploadService",
    )
    .with_code(UPLOAD_VERIFIER_NOT_REGISTERED)
}

#[inline(never)]
pub(super) fn ensure_linked() {
    std::hint::black_box((
        <session_current as crate::procedure::Procedure>::descriptor(),
        <upload_begin as crate::procedure::Procedure>::descriptor(),
    ));
}
