//! 转发到另一个 `TaskService` 执行的 attempt 也能写检查点与推迟：进度经 `TaskControlOperation::Progress` 送回持有 attempt 的一方，
//! 推迟随应答回到持有方，同一 attempt 再转发一次时读回检查点。持有方禁止本机执行，handler 只可能在执行方运行。

use bytes::Bytes;
use kxed_task::{
    LocalCronPlacement, NormalTask, RemoteExecuteError, RemoteExecuteFuture, TaskAffinity,
    TaskControlAdapter, TaskControlError, TaskControlFanout, TaskControlFuture,
    TaskControlOperation, TaskControlUnreachable, TaskCtx, TaskMode, TaskOutcome, TaskOwnerTag,
    TaskRoute, TaskRouteAdapter, TaskService, TaskSettings, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const COORDINATOR: TaskOwnerTag = TaskOwnerTag::from_bytes([0xA1; 16]);

static RUNS: Mutex<Vec<(u8, u32, Option<u32>)>> = Mutex::new(Vec::new());

fn runs(tag: u8) -> Vec<(u32, Option<u32>)> {
    RUNS.lock()
        .unwrap()
        .iter()
        .filter(|(seen, ..)| *seen == tag)
        .map(|(_, attempt, checkpoint)| (*attempt, *checkpoint))
        .collect()
}

/// 第一次运行写检查点后推迟；推迟后的那次运行读回检查点作为结果。
#[derive(Serialize, Deserialize)]
struct Resume {
    tag: u8,
    fail_after_snooze: bool,
}

impl TaskSpec for Resume {
    type Output = u32;
    type Error = String;
    const KEY: u64 = 41_360;
    const NAME: &'static str = "test.forwarded-resume";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}

impl NormalTask for Resume {
    async fn run(self, ctx: &TaskCtx) -> Result<u32, String> {
        let saved = ctx
            .last_checkpoint::<u32>()
            .map_err(|error| error.to_string())?;
        RUNS.lock().unwrap().push((self.tag, ctx.attempt(), saved));
        if let Some(offset) = saved {
            return Ok(offset);
        }
        let oversized = ctx.checkpoint(&"x".repeat(128)).await;
        assert!(matches!(oversized, Err(TaskControlError::TooLarge { .. })));
        ctx.checkpoint(&7_u32)
            .await
            .map_err(|error| error.to_string())?;
        assert_eq!(ctx.last_checkpoint::<u32>(), Ok(Some(7)));
        ctx.snooze_for(Duration::from_millis(20))
            .map_err(|error| error.to_string())?;
        if self.fail_after_snooze {
            return Err("upstream refused".to_owned());
        }
        Ok(0)
    }
}

/// 持有方的选路：总是转发，带上自己的 tag，执行方据此把进度送回来。
struct ForwardFrom {
    executor: Arc<TaskService>,
}

impl TaskRouteAdapter for ForwardFrom {
    fn route(&self, _affinity: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Remote
    }

    fn allows_local_execution(&self) -> bool {
        false
    }

    fn execute_remote(
        &self,
        request: Bytes,
        _deadline: Duration,
        _affinity: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        let executor = self.executor.clone();
        Box::pin(async move {
            executor
                .accept_remote_execution_from(COORDINATOR, request)
                .await
                .map_err(|_| RemoteExecuteError::NotAttempted)
        })
    }
}

/// 执行方的控制面：只认识持有方，持有方在执行方之后创建，所以晚绑定。
#[derive(Default)]
struct BackToCoordinator {
    coordinator: OnceLock<TaskService>,
}

impl TaskControlAdapter for BackToCoordinator {
    fn broadcast(&self, _: TaskControlOperation, _: Bytes, _: Duration) -> TaskControlFanout {
        Box::pin(futures_util::stream::empty())
    }

    fn send_to(
        &self,
        target: TaskOwnerTag,
        op: TaskControlOperation,
        request: Bytes,
        _deadline: Duration,
    ) -> TaskControlFuture {
        let coordinator = self
            .coordinator
            .get()
            .filter(|_| target == COORDINATOR)
            .cloned();
        Box::pin(async move {
            let coordinator = coordinator.ok_or(TaskControlUnreachable::NotDelivered)?;
            coordinator
                .accept_task_control(op, request)
                .await
                .map_err(|_| TaskControlUnreachable::Indeterminate)
        })
    }
}

async fn pair() -> (TaskService, Arc<TaskService>) {
    let control = Arc::new(BackToCoordinator::default());
    let executor = Arc::new(
        TaskService::with_adapters(
            TaskSettings::default(),
            kxed_task::InstalledTaskAdapter::local().inner(),
            Arc::new(LocalCronPlacement),
            control.clone(),
        )
        .unwrap(),
    );
    executor.register_normal::<Resume>().unwrap();
    let coordinator = TaskService::with_adapter(
        TaskSettings::default(),
        Arc::new(ForwardFrom {
            executor: executor.clone(),
        }),
    )
    .unwrap();
    coordinator.register_normal::<Resume>().unwrap();
    assert!(control.coordinator.set(coordinator.clone()).is_ok());
    (coordinator, executor)
}

#[tokio::test]
async fn a_forwarded_attempt_checkpoints_and_snoozes_through_its_coordinator() {
    let (coordinator, executor) = pair().await;
    let task = Resume {
        tag: 1,
        fail_after_snooze: false,
    };
    let outcome = coordinator
        .submit(task)
        .await
        .unwrap()
        .outcome()
        .await
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded(7));
    assert_eq!(runs(1), [(0, None), (0, Some(7))]);
    coordinator.shutdown().await.unwrap();
    executor.as_ref().shutdown().await.unwrap();
}

#[tokio::test]
async fn an_error_after_a_forwarded_snooze_settles_as_a_failure() {
    let (coordinator, executor) = pair().await;
    let task = Resume {
        tag: 2,
        fail_after_snooze: true,
    };
    let outcome = coordinator
        .submit(task)
        .await
        .unwrap()
        .outcome()
        .await
        .unwrap();
    assert!(
        matches!(outcome.as_ref(), TaskOutcome::Failed(_)),
        "{outcome:?}"
    );
    assert_eq!(runs(2), [(0, None)]);
    coordinator.shutdown().await.unwrap();
    executor.as_ref().shutdown().await.unwrap();
}

/// 不知道发帧进程的接收入口无处回送进度，检查点与推迟仍返回 `Unsupported`。
#[tokio::test]
async fn an_execution_without_a_known_coordinator_has_no_checkpoint() {
    let executor = TaskService::new(TaskSettings::default()).unwrap();
    executor.register_normal::<Resume>().unwrap();
    let source = TaskService::with_adapter(
        TaskSettings::default(),
        Arc::new(crate::support::adapters::ForwardAdapter {
            dest: Arc::new(executor.clone()),
        }),
    )
    .unwrap();
    source.register_normal::<Resume>().unwrap();
    let task = Resume {
        tag: 3,
        fail_after_snooze: false,
    };
    let outcome = source.submit(task).await.unwrap().outcome().await.unwrap();
    assert!(
        matches!(outcome.as_ref(), TaskOutcome::Failed(_)),
        "{outcome:?}"
    );
    assert!(runs(3).is_empty());
    source.shutdown().await.unwrap();
    executor.shutdown().await.unwrap();
}
