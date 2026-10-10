//! `replay-dead-letters`：与服务进程共用配置和 Task 存储的一次性命令，重放后由服务进程执行新 Task。

use crate::jobs::ChargeCard;
use kxed::prelude::*;
use kxed::task::{TaskId, TaskService, TaskSpec};

/// 命令进程的入口：与服务进程读同一组配置来源，再经 `run_command` 执行命令体。
pub(crate) async fn run(loader: ConfigLoader) -> kxed::Result<Vec<TaskId>> {
    App::new()
        .config(loader)
        .run_command(replay_dead_letters)
        .await
}

/// 只重放 `ChargeCard` 的死信；`requeue_all_dead` 先列完再重放，重放后再次失败的记录不算进这一轮。
pub(crate) async fn replay_dead_letters(ctx: AppCtx) -> kxed::Result<Vec<TaskId>> {
    let service = ctx.require_state::<TaskService>()?;
    Ok(service.requeue_all_dead(Some(ChargeCard::IDENTITY)).await?)
}
