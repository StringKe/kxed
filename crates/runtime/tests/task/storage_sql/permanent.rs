use super::service_support::{settled, Host};
use super::support::{retrying, DatabaseFixture};
use kxed_core::FailureClass;
use kxed_runtime::task::storage::TaskStore;
use kxed_runtime::task::{
    NormalTask, TaskCtx, TaskFailure, TaskMode, TaskOutcome, TaskSpec, TaskStatus,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

static FATAL_RUNS: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Fatal;

impl TaskSpec for Fatal {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_391;
    const NAME: &'static str = "test.stored-fatal";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;

    fn failure_class(_: &String) -> FailureClass {
        FailureClass::Settled
    }
}

impl NormalTask for Fatal {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        FATAL_RUNS.fetch_add(1, Ordering::AcqRel);
        Err("fatal".to_owned())
    }
}

/// 结局已定的错误不写 retry 检查点：记录直接进入 Failed，结局是首次失败的 `Business`。
#[tokio::test]
async fn a_settled_error_settles_without_a_retry_checkpoint() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1).await;
    host.service.register_normal::<Fatal>().unwrap();
    let submit = host.service.submit(Fatal);
    let task = retrying(submit, "fatal", Duration::from_secs(30))
        .await
        .unwrap();
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        outcome.as_ref(),
        &TaskOutcome::Failed(TaskFailure::Business("fatal".to_owned()))
    );
    let record = fixture.store.get(task.id()).await.unwrap().unwrap();
    assert_eq!(record.status, TaskStatus::Failed);
    assert_eq!(FATAL_RUNS.load(Ordering::Acquire), 1);
    host.service.shutdown().await.unwrap();
}
