//! `replay-dead-letters`：与服务进程共用配置和 Task 存储的一次性命令，重放后由服务进程执行新 Task。

use crate::jobs::ChargeCard;
use kxed::prelude::*;
use kxed::task::{DeadLetterQuery, TaskId, TaskService, TaskSpec};
use std::time::SystemTime;

/// 命令进程的入口：与服务进程读同一组配置来源，再经 `run_command` 执行命令体。
pub(crate) async fn run(loader: ConfigLoader) -> kxed::Result<Vec<TaskId>> {
    App::new()
        .config(loader)
        .run_command(replay_dead_letters)
        .await
}

/// 逐页重放 `ChargeCard` 的死信；`before` 固定为开始时刻，重放后再次失败的记录不算进这一轮。
pub(crate) async fn replay_dead_letters(ctx: AppCtx) -> kxed::Result<Vec<TaskId>> {
    let service = ctx.require_state::<TaskService>()?;
    let mut query = DeadLetterQuery {
        name: Some(ChargeCard::IDENTITY.to_owned()),
        before: Some(SystemTime::now()),
        ..DeadLetterQuery::default()
    };
    let mut replayed = Vec::new();
    loop {
        let page = service.requeue_dead_letters(query.clone()).await?;
        replayed.extend(page.requeued.into_iter().map(|(_, task)| task));
        for (id, error) in page.failed {
            eprintln!("dead letter {id} was not replayed: {error}");
        }
        match page.next {
            Some(next) => query.after = Some(next),
            None => return Ok(replayed),
        }
    }
}
