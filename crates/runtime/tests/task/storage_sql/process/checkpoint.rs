use super::worker::{append, HostState, Worker};
use crate::service_support::{settings, settled};
use crate::support::DatabaseFixture;
use kxed_core::AppCtxAccess as _;
use kxed_runtime::task::{NormalTask, TaskCtx, TaskMode, TaskOutcome, TaskService, TaskSpec};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

/// 每一步做完写一次检查点；`saved` 行在检查点确认之后才写，父进程据此确定可以杀掉 owner。
#[derive(Clone, Serialize, Deserialize)]
pub struct Resumable {
    pub steps: u32,
}

impl TaskSpec for Resumable {
    type Output = u32;
    type Error = String;
    const KEY: u64 = 44_306;
    const NAME: &'static str = "test.stored-process-resumable";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for Resumable {
    async fn run(self, ctx: &TaskCtx) -> Result<u32, String> {
        let state = ctx.app().state::<HostState>().unwrap();
        let resumed = ctx
            .last_checkpoint::<u32>()
            .map_err(|error| error.to_string())?;
        let mut next = resumed.unwrap_or(0);
        append(&state.log, &format!("resumed:{}:{next}", ctx.id()));
        while next < self.steps {
            append(&state.log, &format!("step:{}:{next}", ctx.id()));
            next += 1;
            ctx.checkpoint(&next)
                .await
                .map_err(|error| error.to_string())?;
            append(&state.log, &format!("saved:{}:{next}", ctx.id()));
            tokio::time::sleep(STEP).await;
        }
        Ok(next)
    }
}

/// 一步的业务耗时：长到父进程能在中途 SIGKILL owner。
const STEP: Duration = Duration::from_millis(200);

fn resumed_from(log: &str, id: &str) -> u32 {
    let prefix = format!("resumed:{id}:");
    log.lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .expect("the second owner ran the handler")
        .parse()
        .unwrap()
}

/// owner 写入检查点后收到 SIGKILL，接管进程从最近一次检查点恢复，跳过已完成步骤。
#[tokio::test]
async fn sigkill_owner_resumes_from_the_last_checkpoint_in_another_process() {
    let fixture = DatabaseFixture::new().await;
    let directory = tempfile::tempdir().unwrap();
    let producer = TaskService::with_storage(
        settings(),
        Default::default(),
        Arc::new(fixture.store.clone()),
    )
    .await
    .unwrap();
    producer.register_normal::<Resumable>().unwrap();
    let task = producer
        .submit(Resumable { steps: 8 })
        .max_result(128)
        .after(Duration::from_millis(300))
        .await
        .unwrap();
    producer.shutdown().await.unwrap();
    let id = task.id().to_string();
    let mut first = Worker::start(&fixture, directory.path(), 1).await;
    let saved = format!("saved:{id}:3");
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !first.log().contains(&saved) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    first.signal("-KILL");
    let killed = first.log();
    let second = Worker::start_survivor(&fixture, directory.path(), 2).await;
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded(8));
    let log = second.log();
    let from = resumed_from(&log, &id);
    let last_saved = killed
        .lines()
        .filter_map(|line| line.strip_prefix(&format!("saved:{id}:")))
        .map(|step| step.parse::<u32>().unwrap())
        .max()
        .unwrap();
    assert!(
        (last_saved..=last_saved + 1).contains(&from),
        "resumed at {from} after step {last_saved} was saved"
    );
    for step in 0..from {
        assert!(
            !log.contains(&format!("step:{id}:{step}\n")),
            "step {step} ran again:\n{log}"
        );
    }
}
