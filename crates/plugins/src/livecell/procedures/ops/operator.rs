//! 运维范围：调用者当前租户是 `Operators::tenant` 且角色属于 `Operators::roles`，内置运维页的 procedure 与页面放行统一在此判定。

use crate::livecell::ctx::AppCtxLivecell;
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_livecell::fly::{ResourceError, ResourceErrorKind};

/// 匿名或没有身份的调用返回 `false`，其余存储与账户故障照常冒泡。
pub(crate) async fn allows(ctx: &AppCtx) -> Result<bool, AppErr> {
    let viewer = match ctx.viewer() {
        Ok(viewer) => viewer,
        Err(error) if error.status() == StatusCode::UNAUTHORIZED => return Ok(false),
        Err(error) => return Err(error),
    };
    let accounts = ctx.fly_accounts()?;
    let Some(operators) = accounts.operators() else {
        return Err(AppErr::internal("the operations tenant is not registered"));
    };
    if viewer.subject().is_none() || viewer.tenant() != Some(operators.tenant.as_str()) {
        return Ok(false);
    }
    let role = accounts
        .member_role_of(&viewer)
        .await
        .map_err(|error| AppErr::internal(error.to_string()))?;
    Ok(role
        .as_deref()
        .is_some_and(|role| operators.roles.iter().any(|allowed| allowed == role)))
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
