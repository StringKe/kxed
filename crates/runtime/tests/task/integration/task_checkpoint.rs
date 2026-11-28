//! 显式内存模式下 `TaskCtx::checkpoint` 的进度随重试带到下一次 attempt；超出声明 `max_input` 的进度被拒，attempt 不受影响。

use kxed_core::CallFailure;
use kxed_runtime::task::{
    NormalTask, RetryPolicy, TaskControlError, TaskCtx, TaskMode, TaskOutcome, TaskService,
    TaskSettings, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::Duration;

static SEEN: Mutex<Vec<Option<u32>>> = Mutex::new(Vec::new());

/// 第一次 attempt 记下做完的条数后失败，重试从记下的位置继续。
#[derive(Clone, Serialize, Deserialize)]
struct Ledger;

impl TaskSpec for Ledger {
    type Output = u32;
    type Error = String;
    const KEY: u64 = 41_330;
    const NAME: &'static str = "test.checkpoint-ledger";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for Ledger {
    async fn run(self, ctx: &TaskCtx) -> Result<u32, String> {
        let last = ctx
            .last_checkpoint::<u32>()
            .map_err(|error| error.to_string())?;
        SEEN.lock().unwrap().push(last);
        match last {
            None => {
                ctx.checkpoint(&5_u32)
                    .await
                    .map_err(|error| error.to_string())?;
                Err("interrupted after the first batch".to_owned())
            }
            Some(done) => Ok(done + 1),
        }
    }
}

#[tokio::test]
async fn checkpoint_progress_carries_to_the_retried_attempt_in_memory_mode() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<Ledger>().unwrap();
    let handle = service
        .submit(Ledger)
        .retry(RetryPolicy::fixed(2, Duration::ZERO).idempotent())
        .await
        .unwrap();
    let outcome = handle.outcome().await.unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded(6));
    assert_eq!(*SEEN.lock().unwrap(), [None, Some(5)]);
    service.shutdown().await.unwrap();
}

/// 进度编码后超过声明的 64 字节时被拒，记录与 attempt 不变，之后写一个小的进度照常成功。
#[derive(Clone, Serialize, Deserialize)]
struct Oversized;

impl TaskSpec for Oversized {
    type Output = String;
    type Error = String;
    const KEY: u64 = 41_331;
    const NAME: &'static str = "test.checkpoint-oversized";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for Oversized {
    async fn run(self, ctx: &TaskCtx) -> Result<String, String> {
        let refused = ctx.checkpoint(&vec![0_u8; 256]).await.unwrap_err();
        assert_eq!(refused, TaskControlError::TooLarge { limit: 64 });
        ctx.checkpoint(&1_u8)
            .await
            .map_err(|error| error.to_string())?;
        assert_eq!(ctx.last_checkpoint::<u8>(), Ok(Some(1)));
        assert_eq!(
            ctx.last_checkpoint::<String>(),
            Err(TaskControlError::Codec)
        );
        Ok(refused.code().to_owned())
    }
}

#[tokio::test]
async fn an_oversized_checkpoint_is_refused_without_failing_the_attempt() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<Oversized>().unwrap();
    let handle = service.submit(Oversized).await.unwrap();
    let outcome = handle.outcome().await.unwrap();
    assert_eq!(
        outcome.as_ref(),
        &TaskOutcome::Succeeded("task_too_large".to_owned())
    );
    service.shutdown().await.unwrap();
}
