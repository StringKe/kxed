//! `replay-dead-letters`：与服务进程共用配置和 Task 存储的一次性命令，重放后由服务进程执行新 Task。

use crate::jobs::ChargeCard;
use kxed::prelude::*;
use kxed::{DeadLetterQuery, TaskId, TaskService, TaskSpec};

const PAGE: usize = 256;

/// 命令进程的入口：按服务进程同一组队列默认值加载配置，再经 `run_command` 执行命令体。
pub(crate) async fn run(loader: ConfigLoader) -> kxed::Result<Vec<TaskId>> {
    App::new()
        .run_command(crate::with_queue_defaults(loader)?, replay_dead_letters)
        .await
}

/// 先列完再重放：重放出的 Task 若再次失败会以更晚的时刻重新进入死信，边列边放会把它们也算进这一轮。
pub(crate) async fn replay_dead_letters(ctx: AppCtx) -> kxed::Result<Vec<TaskId>> {
    let service = ctx.require_state::<TaskService>()?;
    let mut dead = Vec::new();
    let mut after = None;
    loop {
        let query = DeadLetterQuery {
            identity: Some(ChargeCard::IDENTITY.to_owned()),
            after,
            limit: PAGE,
        };
        let page = service.dead_letters(query).await?;
        dead.extend(page.letters.iter().map(|letter| letter.id));
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    let mut replayed = Vec::with_capacity(dead.len());
    for id in dead {
        replayed.push(service.requeue_dead(id).await?);
    }
    Ok(replayed)
}
