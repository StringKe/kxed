use crate::{active_runtime_weak, dispatch_error_from_reject, AppCtx, AppErr, Reject};
use axum::http::StatusCode;

/// `#[dispatch]` handler 的 `AppCtx` 参数不进 wire：执行侧取所在进程的 state。
/// 不要求 runtime 仍可接纳新工作，drain 期间已到达的调用照常执行。
#[doc(hidden)]
pub fn dispatch_app_ctx() -> std::result::Result<AppCtx, AppErr> {
    let runtime = active_runtime_weak()
        .upgrade()
        .ok_or_else(|| dispatch_error_from_reject(Reject::Closed))?;
    Ok(AppCtx::new(runtime.plugin_state.clone()))
}

/// 应答已从对端返回但解不开：handler 已经执行，与应答送不回同为网关错误，调用方不应盲目重试。
#[doc(hidden)]
pub fn dispatch_reply_undecodable() -> AppErr {
    AppErr::new(StatusCode::BAD_GATEWAY, "dispatch reply undecodable")
        .with_code("dispatch_reply_undecodable")
}
