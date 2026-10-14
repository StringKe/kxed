use super::events::{Kind, Watch};
use super::ledger;
use kxed::prelude::*;
use kxed::task::{TaskOutcome, TaskService};
use std::time::Duration;

/// 持有执行槽 `hold_ms` 后写一行外部账本再返回；账本写入就是要证明只提交一次的业务副作用。
/// `write` 为假时不写账本直接返回：handler 在切断之后返回，终态提交只能卡在断开的连接上。
#[derive(Serialize, Deserialize)]
pub struct Ledgered {
    sequence: u64,
    hold_ms: u64,
    write: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settled {
    pub task: String,
    pub sequence: u64,
    pub pid: u32,
    pub attempt: u32,
}

#[task(max_input = 64, max_result = 64)]
impl NormalTask for Ledgered {
    async fn run(self, ctx: &TaskCtx) -> Result<(u64, u32, u32), String> {
        let watch = Watch::start(ctx.id(), ctx.attempt());
        tokio::time::sleep(Duration::from_millis(self.hold_ms)).await;
        if self.write {
            watch.record(Kind::SideEffect);
            ledger::append(&ctx.id().to_string(), ctx.attempt()).await;
            watch.record(Kind::Committed);
        }
        watch.returned();
        Ok((self.sequence, std::process::id(), ctx.attempt()))
    }
}

pub async fn submit(
    ctx: &AppCtx,
    count: u64,
    hold_ms: u64,
    write: bool,
) -> Result<Vec<String>, String> {
    let mut ids = Vec::new();
    for sequence in 0..count {
        let handle = ctx
            .submit(Ledgered {
                sequence,
                hold_ms,
                write,
            })
            .await
            .map_err(|error| error.to_string())?;
        ids.push(handle.id().to_string());
    }
    Ok(ids)
}

/// 按 id 回查并等终态；提交方可以是另一个进程，结果只来自共享存储。
pub async fn outcomes(ctx: &AppCtx, ids: &[&str]) -> Result<Vec<Settled>, String> {
    let mut settled = Vec::with_capacity(ids.len());
    for &id in ids {
        let handle = ctx
            .lookup_task::<Ledgered>(id)
            .await
            .map_err(|error| format!("lookup {id}: {error}"))?;
        let outcome = handle
            .outcome()
            .await
            .map_err(|error| format!("outcome {id}: {error}"))?;
        match outcome.as_ref() {
            TaskOutcome::Succeeded((sequence, pid, attempt)) => settled.push(Settled {
                task: id.to_owned(),
                sequence: *sequence,
                pid: *pid,
                attempt: *attempt,
            }),
            other => return Err(format!("ledger Task {id} did not succeed: {other:?}")),
        }
    }
    Ok(settled)
}

pub fn storage_errors(service: &TaskService) -> Vec<(String, u64)> {
    const PREFIX: &str = "kxed_task_storage_errors_total{operation=\"";
    service
        .render_metrics()
        .lines()
        .filter_map(|line| {
            let (operation, rest) = line.strip_prefix(PREFIX)?.split_once('"')?;
            let count = rest.rsplit_once(' ')?.1.parse().ok()?;
            Some((operation.to_owned(), count))
        })
        .collect()
}
