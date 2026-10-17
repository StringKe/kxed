use crate::plugin::{AppState, PluginResult};
use crate::ConfigRepository;

/// 命令进程的框架 state：facade 在启动档命令进程里经 `provide_framework_state` 注入，离线档由 [`offline_state`] 放入。
/// 带后台工作的 plugin 在 `start` 里用 [`CommandProcess::is_active`] 判断，跳过会改动共享状态的工作，例如自动迁移与同步 relay。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CommandProcess;

impl CommandProcess {
    /// `PluginRun` 只有缺了就报错的 `require_state`，判断是否存在要传 `ctx.app_state()`。
    pub fn is_active(state: &AppState) -> bool {
        state.contains::<Self>()
    }

    /// 离线档的命令进程：plugin 没有启动，`require_state` 与 facade 据此把缺 state 的报错指向 `offline` 标记。
    pub fn is_offline(state: &AppState) -> bool {
        state.contains::<Offline>()
    }
}

struct Offline;

/// 离线命令的上下文 state：只有配置与 [`CommandProcess`]，`ctx.config::<T>()` 可用，plugin 提供的 state 一律缺席。
pub fn offline_state(repository: ConfigRepository) -> PluginResult<AppState> {
    let state = AppState::with_framework_state(repository)?;
    state.insert("kxed", CommandProcess)?;
    state.insert("kxed", Offline)?;
    Ok(state)
}
