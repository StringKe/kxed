use super::support::{DatabaseFixture, admission, claim};
use bytes::Bytes;
use kxed_runtime::task::TaskStatus;
use kxed_runtime::task::storage::{
    MAX_STORED_TASK_BYTES, TaskCheckpoint, TaskStore, TaskStoreError,
};

#[tokio::test]
async fn checkpoints_preserve_fencing_and_snapshot_reads_match_durable_progress() {
    let fixture = DatabaseFixture::new().await;
    let input = admission();
    fixture.store.admit(input.clone()).await.unwrap();
    let record = fixture.store.claim(claim(1)).await.unwrap().pop().unwrap();
    let lease = record.lease.unwrap();
    let progress = TaskCheckpoint {
        input: Bytes::from_static(b"attempt=1"),
        due_unix_ms: i64::MAX,
        status: TaskStatus::Scheduled,
        attempt: 1,
        sequence: 1,
    };
    assert!(
        fixture
            .store
            .checkpoint(lease, progress.clone())
            .await
            .unwrap()
    );
    assert!(
        fixture
            .store
            .checkpoint(lease, progress.clone())
            .await
            .unwrap()
    );
    let snapshot = fixture
        .store
        .inspect(input.id)
        .await
        .unwrap()
        .found()
        .unwrap();
    assert_eq!(snapshot.status, TaskStatus::Scheduled);
    assert_eq!(snapshot.lease, Some(lease));
    let saved = fixture.store.get(input.id).await.unwrap().unwrap();
    assert_eq!(saved.admission.input, progress.input);
    assert_eq!(saved.admission.fingerprint, input.fingerprint);
    assert_eq!(saved.admission.due_unix_ms, i64::MAX);
    assert!(fixture.store.release(lease).await.unwrap());
    let released = fixture
        .store
        .inspect(input.id)
        .await
        .unwrap()
        .found()
        .unwrap();
    assert_eq!(released.status, TaskStatus::Scheduled);
    assert!(fixture.store.claim(claim(2)).await.unwrap().is_empty());
    assert!(!fixture.store.checkpoint(lease, progress).await.unwrap());
}

#[tokio::test]
async fn invalid_and_cancelled_checkpoints_cannot_change_saved_input() {
    let fixture = DatabaseFixture::new().await;
    let input = admission();
    fixture.store.admit(input.clone()).await.unwrap();
    let lease = fixture.store.claim(claim(1)).await.unwrap()[0]
        .lease
        .unwrap();
    for progress in [
        TaskCheckpoint {
            input: Bytes::new(),
            due_unix_ms: 0,
            status: TaskStatus::Succeeded,
            attempt: 0,
            sequence: 0,
        },
        TaskCheckpoint {
            input: Bytes::from(vec![0; MAX_STORED_TASK_BYTES + 1]),
            due_unix_ms: 0,
            status: TaskStatus::Running,
            attempt: 0,
            sequence: 0,
        },
    ] {
        assert_eq!(
            fixture.store.checkpoint(lease, progress).await,
            Err(TaskStoreError::InvalidRecord)
        );
    }
    fixture
        .store
        .cancel(
            input.id,
            Bytes::from_static(b"cancel"),
            std::time::Duration::from_secs(5),
            kxed_core::audit::Actor::system(),
        )
        .await
        .unwrap();
    assert!(
        !fixture
            .store
            .checkpoint(
                lease,
                TaskCheckpoint {
                    input: Bytes::new(),
                    due_unix_ms: 0,
                    status: TaskStatus::Running,
                    attempt: 0,
                    sequence: 0,
                }
            )
            .await
            .unwrap()
    );
    let saved = fixture.store.get(input.id).await.unwrap().unwrap();
    assert_eq!(saved.admission.input, input.input);
    assert_eq!(saved.status, TaskStatus::Cancelled);
}

static RUNS: std::sync::Mutex<Vec<(u32, Option<u32>)>> = std::sync::Mutex::new(Vec::new());

/// 第一次运行写检查点并推迟自己，第二次运行读回检查点后成功。
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Settle;

impl kxed_runtime::task::TaskSpec for Settle {
    type Output = u32;
    type Error = String;
    const KEY: u64 = 44_320;
    const NAME: &'static str = "test.sql-snooze-settle";
    const MODE: kxed_runtime::task::TaskMode = kxed_runtime::task::TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl kxed_runtime::task::NormalTask for Settle {
    async fn run(self, ctx: &kxed_runtime::task::TaskCtx) -> Result<u32, String> {
        let last = ctx
            .last_checkpoint::<u32>()
            .map_err(|error| error.to_string())?;
        RUNS.lock().unwrap().push((ctx.attempt(), last));
        if let Some(done) = last {
            return Ok(done);
        }
        ctx.checkpoint(&7_u32)
            .await
            .map_err(|error| error.to_string())?;
        ctx.snooze_for(std::time::Duration::from_millis(200))
            .map_err(|error| error.to_string())?;
        Ok(0)
    }
}

/// 持久模式下推迟写回同一 attempt：记录交还后由存储按 due 再领取，第二次运行仍是 attempt 0，读回推迟前写下的检查点。
#[tokio::test]
async fn a_snoozed_durable_attempt_reruns_with_the_same_attempt_and_its_checkpoint() {
    use crate::service_support::{settings, settled};
    let fixture = DatabaseFixture::new().await;
    let store = std::sync::Arc::new(fixture.store.clone());
    let service =
        kxed_runtime::task::TaskService::with_storage(settings(), Default::default(), store)
            .await
            .unwrap();
    service.register_normal::<Settle>().unwrap();
    let handle = service.submit(Settle).max_result(128).await.unwrap();
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&handle))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        outcome.as_ref(),
        &kxed_runtime::task::TaskOutcome::Succeeded(7)
    );
    assert_eq!(*RUNS.lock().unwrap(), [(0, None), (0, Some(7))]);
    service.shutdown().await.unwrap();
}

/// 推迟一小时，执行期限只剩 `UNTESTED_DEADLINE`。
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Overdue;

impl kxed_runtime::task::TaskSpec for Overdue {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_321;
    const NAME: &'static str = "test.sql-snooze-overdue";
    const MODE: kxed_runtime::task::TaskMode = kxed_runtime::task::TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl kxed_runtime::task::NormalTask for Overdue {
    async fn run(self, ctx: &kxed_runtime::task::TaskCtx) -> Result<(), String> {
        ctx.snooze_for(std::time::Duration::from_secs(3600))
            .map_err(|error| error.to_string())
    }
}

/// 持久模式下推迟到执行期限之后：立即按期限结算，记录不回到 Scheduled 挂着。
#[tokio::test]
async fn a_durable_snooze_past_the_deadline_settles_as_deadline_exceeded() {
    use crate::service_support::{settings, settled};
    let fixture = DatabaseFixture::new().await;
    let store = std::sync::Arc::new(fixture.store.clone());
    let service =
        kxed_runtime::task::TaskService::with_storage(settings(), Default::default(), store)
            .await
            .unwrap();
    service.register_normal::<Overdue>().unwrap();
    let handle = service
        .submit(Overdue)
        .max_result(128)
        .timeout(kxed_core::testing::UNTESTED_DEADLINE)
        .await
        .unwrap();
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&handle))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        outcome.as_ref(),
        &kxed_runtime::task::TaskOutcome::DeadlineExceeded
    );
    let saved = fixture.store.get(handle.id()).await.unwrap().unwrap();
    assert_eq!(saved.status, TaskStatus::DeadlineExceeded);
    service.shutdown().await.unwrap();
}
