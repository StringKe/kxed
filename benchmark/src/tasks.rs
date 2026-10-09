//! 不经 App 的独立 `TaskService` 基准：service 自身没有公开提交入口，提交只有 `ctx.submit`，
//! 所以把它放进只含它的 `AppState` 造出 `AppCtx`。

use kxed::plugin::AppState;
use kxed::task::TaskService;
use kxed::AppCtx;

pub fn ctx(service: &TaskService) -> Result<AppCtx, String> {
    AppState::with_framework_state(service.clone())
        .map(AppCtx::new)
        .map_err(|error| format!("TaskService state: {error}"))
}
