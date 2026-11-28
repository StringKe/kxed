//! `TaskCtx::snooze_for` 后返回 `Ok` 不结算：同一 attempt 推迟后再运行，不消耗重试次数；超过 30 天被拒，返回 `Err` 时标记作废。

use kxed_core::CallFailure;
use kxed_runtime::task::{
    NormalTask, TaskControlError, TaskCtx, TaskFailure, TaskMode, TaskOutcome, TaskService,
    TaskSettings, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::Duration;

static ATTEMPTS: Mutex<Vec<(u8, u32)>> = Mutex::new(Vec::new());

fn runs(tag: u8) -> Vec<u32> {
    ATTEMPTS
        .lock()
        .unwrap()
        .iter()
        .filter(|(seen, _)| *seen == tag)
        .map(|(_, attempt)| *attempt)
        .collect()
}

/// 前 `snoozes` 次运行推迟 20ms，`usize::MAX` 时每次推迟一小时；`fail` 时推迟后返回错误。
#[derive(Clone, Serialize, Deserialize)]
struct Wait {
    tag: u8,
    snoozes: usize,
    fail: bool,
}

impl TaskSpec for Wait {
    type Output = usize;
    type Error = String;
    const KEY: u64 = 41_340;
    const NAME: &'static str = "test.snooze-wait";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for Wait {
    async fn run(self, ctx: &TaskCtx) -> Result<usize, String> {
        ATTEMPTS.lock().unwrap().push((self.tag, ctx.attempt()));
        let ran = runs(self.tag).len();
        let too_long = ctx.snooze_for(Duration::from_secs(31 * 24 * 3600));
        assert!(matches!(
            too_long,
            Err(TaskControlError::SnoozeTooLong { .. })
        ));
        assert_eq!(too_long.unwrap_err().code(), "task_invalid_snooze");
        if ran <= self.snoozes {
            let delay = if self.snoozes == usize::MAX {
                Duration::from_secs(3600)
            } else {
                Duration::from_millis(20)
            };
            ctx.snooze_for(delay).map_err(|error| error.to_string())?;
            if self.fail {
                return Err("upstream refused".to_owned());
            }
        }
        Ok(ran)
    }
}

#[tokio::test]
async fn snooze_reruns_the_same_attempt_without_spending_retries() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<Wait>().unwrap();
    let task = Wait {
        tag: 1,
        snoozes: 2,
        fail: false,
    };
    let outcome = service.submit(task).await.unwrap().outcome().await.unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded(3));
    assert_eq!(runs(1), [0, 0, 0]);
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_error_after_snooze_settles_as_a_failure() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<Wait>().unwrap();
    let task = Wait {
        tag: 2,
        snoozes: 1,
        fail: true,
    };
    let outcome = service.submit(task).await.unwrap().outcome().await.unwrap();
    let TaskOutcome::Failed(TaskFailure::Business(error)) = outcome.as_ref() else {
        panic!("a failed snoozing attempt settles: {outcome:?}");
    };
    assert_eq!(error, "upstream refused");
    assert_eq!(runs(2), [0]);
    service.shutdown().await.unwrap();
}

/// 推迟目标时刻超出执行期限时立即按 `DeadlineExceeded` 结算，handler 跳过运行。
#[tokio::test]
async fn a_snooze_past_the_deadline_settles_as_deadline_exceeded() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<Wait>().unwrap();
    let task = Wait {
        tag: 3,
        snoozes: usize::MAX,
        fail: false,
    };
    let handle = service
        .submit(task)
        .timeout(kxed_core::testing::UNTESTED_DEADLINE)
        .await
        .unwrap();
    let outcome = handle.outcome().await.unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::DeadlineExceeded);
    assert_eq!(runs(3), [0]);
    service.shutdown().await.unwrap();
}
