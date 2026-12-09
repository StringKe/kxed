//! 运维范围：内置运维页的 procedure 统一交由 `core::auth::Authorizer` 按 `Ops::Action::"ManageOps"` 判定。

use kxed_core::auth::AuthzRequest;
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_livecell::fly::{ResourceError, ResourceErrorKind};

pub const DEFAULT_OPS_PROCEDURE_ACTION: &str = "Ops::Action::\"ManageOps\"";

/// 匿名或无权返回 `false`，授权引擎未注册或存储故障照常冒泡。
pub(crate) async fn allows(ctx: &AppCtx) -> Result<bool, AppErr> {
    let Some(principal) = ctx.auth().principal() else {
        return Ok(false);
    };
    let req = AuthzRequest::new(principal, DEFAULT_OPS_PROCEDURE_ACTION)
        .with_context(ctx.auth().auth_context());
    let decision = ctx.auth().inspect_request(&req).await?;
    Ok(decision.is_allowed())
}

pub(crate) async fn require_operator(ctx: &AppCtx) -> Result<(), AppErr> {
    match allows(ctx).await? {
        true => Ok(()),
        false => Err(AppErr::forbidden()),
    }
}

/// 数据面的失败按种类换成 `AppErr`：找不到与无权照原样，存储不可用可重试。
pub(crate) fn app_err(error: ResourceError) -> AppErr {
    let message = error.message().to_owned();
    match error.kind() {
        ResourceErrorKind::NotFound => AppErr::not_found(),
        ResourceErrorKind::Denied => AppErr::forbidden(),
        ResourceErrorKind::Invalid => AppErr::unprocessable(message),
        ResourceErrorKind::Conflict => AppErr::conflict(message),
        _ => AppErr::new(StatusCode::SERVICE_UNAVAILABLE, message),
    }
}
