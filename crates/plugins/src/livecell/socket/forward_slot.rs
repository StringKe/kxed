use crate::livecell::forward::LivecellForward;
use crate::livecell::CommandTasks;
use std::sync::{Arc, OnceLock};

/// build 期注册、start 期填充的槽位：WS 路由必须在 build 期挂上，而 LivecellForward 与 plugin task group 到 start 期才存在。
/// 转发器为空即 N=1、forward 关闭或 `auto` 尚未激活。
pub(crate) struct ForwardSlot {
    forward: OnceLock<Arc<LivecellForward>>,
    pub(super) commands: CommandTasks,
}

impl ForwardSlot {
    pub(crate) fn new() -> Self {
        Self {
            forward: OnceLock::new(),
            commands: CommandTasks::default(),
        }
    }

    pub(crate) fn set(&self, forward: Arc<LivecellForward>) {
        let _ = self.forward.set(forward);
    }

    pub(crate) fn install_commands(&self, tasks: kxed_core::plugin::PluginTasks) {
        self.commands.install(tasks);
    }

    #[cfg(test)]
    pub(crate) fn commands(&self) -> &CommandTasks {
        &self.commands
    }

    pub(crate) fn get(&self) -> Option<Arc<LivecellForward>> {
        self.forward.get().cloned()
    }
}
