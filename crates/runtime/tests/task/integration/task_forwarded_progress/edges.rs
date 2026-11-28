//! 转发执行的检查点在持有方那边找不到 attempt、送不到持有方，以及显式内存模式下输入加进度装不进一帧时的结局。

use super::{pair, Forward, COORDINATOR};
use crate::support::gate;
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::task::{
    NormalTask, TaskControlError, TaskCtx, TaskFailure, TaskMode, TaskOutcome, TaskOwnerTag,
    TaskService, TaskSpec, MAX_TASK_INPUT_BYTES,
};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::Duration;

/// 执行方不认识的发帧进程：控制面把进度投给它时送不到。
const STRANGER: TaskOwnerTag = TaskOwnerTag::from_bytes([0xB2; 16]);
const LATE_RELEASE: u64 = 41_362_001;
const LATE_DONE: u64 = 41_362_002;

static SEEN: Mutex<Vec<(&'static str, Result<(), TaskControlError>)>> = Mutex::new(Vec::new());

fn seen(name: &str) -> Vec<Result<(), TaskControlError>> {
    let seen = SEEN.lock().unwrap();
    let mine = seen.iter().filter(|(seen, _)| *seen == name);
    mine.map(|(_, result)| *result).collect()
}

/// 等测试放行后才写检查点：放行时持有方已经收尾这次 attempt。
#[derive(Serialize, Deserialize)]
struct Late;

impl TaskSpec for Late {
    type Output = u32;
    type Error = String;
    const KEY: u64 = 41_362;
    const NAME: &'static str = "test.forwarded-late";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}

impl NormalTask for Late {
    async fn run(self, ctx: &TaskCtx) -> Result<u32, String> {
        gate(LATE_RELEASE).wait().await;
        let written = ctx.checkpoint(&1_u32).await;
        SEEN.lock().unwrap().push((Self::NAME, written));
        gate(LATE_DONE).open();
        Ok(0)
    }
}

/// 立即写检查点并照常成功，结论只记下来。
#[derive(Serialize, Deserialize)]
struct Stray;

impl TaskSpec for Stray {
    type Output = u32;
    type Error = String;
    const KEY: u64 = 41_363;
    const NAME: &'static str = "test.forwarded-stray";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}

impl NormalTask for Stray {
    async fn run(self, ctx: &TaskCtx) -> Result<u32, String> {
        let written = ctx.checkpoint(&1_u32).await;
        SEEN.lock().unwrap().push((Self::NAME, written));
        Ok(0)
    }
}

/// 输入与检查点各自在声明上限内，合起来超过一帧：第一次转发不带进度装得下，推迟后再转发装不下。
#[derive(Serialize, Deserialize)]
struct Bulky(String);

const HALF_FRAME: usize = MAX_TASK_INPUT_BYTES * 2 / 3;

impl TaskSpec for Bulky {
    type Output = u32;
    type Error = String;
    const KEY: u64 = 41_364;
    const NAME: &'static str = "test.forwarded-bulky";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = MAX_TASK_INPUT_BYTES;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}

impl NormalTask for Bulky {
    async fn run(self, ctx: &TaskCtx) -> Result<u32, String> {
        let saved = ctx.last_checkpoint::<String>();
        let first = matches!(saved, Ok(None));
        let written = match first {
            true => ctx.checkpoint(&"p".repeat(HALF_FRAME)).await,
            false => Ok(()),
        };
        SEEN.lock().unwrap().push((Self::NAME, written));
        ctx.snooze_for(Duration::from_millis(20))
            .map_err(|error| error.to_string())?;
        Ok(0)
    }
}

async fn settled<T: TaskSpec>(service: &TaskService, task: T) -> TaskOutcome<T::Output, T::Error>
where
    T::Output: Clone,
    T::Error: Clone,
{
    let handle = service.submit(task).await.unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, handle.outcome()).await;
    outcome
        .expect("the coordinator settles the attempt")
        .unwrap()
        .as_ref()
        .clone()
}

/// 持有方已经收尾这次 attempt（这里是转发结果未知），之后送回的进度得到 `LeaseLost`，不会写进别的 attempt。
#[tokio::test]
async fn progress_after_the_coordinator_settled_the_attempt_is_lease_lost() {
    let (coordinator, executor) = pair(COORDINATOR, Forward::Detached, |service| {
        service.register_normal::<Late>().unwrap()
    });
    let outcome = settled(&coordinator, Late).await;
    assert!(matches!(outcome, TaskOutcome::Failed(_)), "{outcome:?}");
    gate(LATE_RELEASE).open();
    tokio::time::timeout(EVENT_LIMIT, gate(LATE_DONE).wait())
        .await
        .expect("the detached handler writes its checkpoint");
    assert_eq!(seen(Late::NAME), [Err(TaskControlError::LeaseLost)]);
    coordinator.shutdown().await.unwrap();
    executor.as_ref().shutdown().await.unwrap();
}

/// 控制面送不到持有方时 `checkpoint` 返回 `OwnerUnavailable`，handler 可以照常继续。
#[tokio::test]
async fn progress_that_cannot_reach_the_coordinator_is_owner_unavailable() {
    let (coordinator, executor) = pair(STRANGER, Forward::Remote, |service| {
        service.register_normal::<Stray>().unwrap()
    });
    assert_eq!(
        settled(&coordinator, Stray).await,
        TaskOutcome::Succeeded(0)
    );
    assert_eq!(seen(Stray::NAME), [Err(TaskControlError::OwnerUnavailable)]);
    coordinator.shutdown().await.unwrap();
    executor.as_ref().shutdown().await.unwrap();
}

/// 显式内存模式的亲和选路：输入加进度超过单帧上限时不回落本机，本次 attempt 按 `NotExecuted` 交给 `RetryPolicy`，handler 跳过运行。
#[tokio::test]
async fn an_affine_frame_too_large_for_input_and_progress_is_not_executed() {
    let (coordinator, executor) = pair(COORDINATOR, Forward::Affine, |service| {
        service.register_normal::<Bulky>().unwrap()
    });
    let outcome = settled(&coordinator, Bulky("i".repeat(HALF_FRAME))).await;
    assert_eq!(
        outcome,
        TaskOutcome::Failed(TaskFailure::NotExecuted { attempt: 0 })
    );
    assert_eq!(seen(Bulky::NAME), [Ok(())]);
    coordinator.shutdown().await.unwrap();
    executor.as_ref().shutdown().await.unwrap();
}
