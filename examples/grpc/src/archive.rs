use kxed::prelude::*;
use std::sync::Mutex;

/// 存档过的名字。Task 在 worker 上执行，经 `TaskCtx::require_state` 读到与 service 同一份 state。
#[derive(Default)]
pub(crate) struct Archived(Mutex<Vec<String>>);

impl Archived {
    #[cfg(test)]
    pub(crate) fn names(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

/// 输入上限压到 64 字节，名字过长时提交本身失败，示例借此演示 `TaskSubmitError` 到 gRPC 状态的映射。
#[task(identity = "grpc.archive-greeting", max_input = 64)]
pub(crate) struct ArchiveGreeting {
    pub(crate) name: String,
}

impl NormalTask for ArchiveGreeting {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let archived = ctx.require_state::<Archived>()?;
        archived
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(self.name);
        Ok(())
    }
}
