use super::service_support::{settled, until_async, Host, Probe};
use super::support::DatabaseFixture;
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::task::{
    NormalTask, QueueSettings, TaskCtx, TaskMode, TaskOutcome, TaskSpec, TaskStatus,
    TaskSubmitError, UniqueConflict, DEFAULT_TASK_QUEUE,
};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

fn probes(count: usize) -> impl Iterator<Item = Probe> {
    (0..count).map(|_| Probe {
        wait: false,
        failures: 0,
    })
}

/// 一批同类型 Task 一次接纳，handle 与输入同序、各自执行完；空批返回空列表。
#[tokio::test]
async fn submit_all_admits_a_batch_that_runs_to_completion() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let handles = host.service.submit_all(probes(3)).await.unwrap();
    let ids: HashSet<_> = handles.iter().map(|handle| handle.id()).collect();
    assert_eq!(ids.len(), 3);
    for handle in &handles {
        let outcome = tokio::time::timeout(EVENT_LIMIT, settled(handle))
            .await
            .expect("the batch runs")
            .unwrap();
        assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    }
    let empty = host.service.submit_all(probes(0)).await.unwrap();
    assert!(empty.is_empty());
    host.service.shutdown().await.unwrap();
}

/// 满批 1000 条按多行 INSERT 在缺省 `admission_timeout`（1s）内写完，返回 1000 个不同的 handle，存储里同样是 1000 条。
#[tokio::test]
async fn submit_all_admits_a_full_batch_within_the_admission_timeout() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let delayed = (0..1_000).map(|_| Probe {
        wait: true,
        failures: 0,
    });
    let handles = host.service.submit_all(delayed).await.unwrap();
    let ids: HashSet<_> = handles.iter().map(|handle| handle.id()).collect();
    assert_eq!(ids.len(), 1_000);
    let backlog = host.service.backlog().await.unwrap();
    let unfinished: u64 = backlog.iter().map(|entry| entry.unfinished).sum();
    assert_eq!(unfinished, 1_000, "{backlog:?}");
    host.service.shutdown().await.unwrap();
}

/// 超过 1000 条整批以 `TooLarge` 拒绝，存储里一条都没有。
#[tokio::test]
async fn submit_all_refuses_more_than_a_thousand_tasks_and_writes_none() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let refused = host.service.submit_all(probes(1_001)).await;
    assert!(
        matches!(refused, Err(TaskSubmitError::TooLarge)),
        "{:?}",
        refused.err()
    );
    let backlog = host.service.backlog().await.unwrap();
    assert!(
        backlog.iter().all(|entry| entry.unfinished == 0),
        "{backlog:?}"
    );
    host.service.shutdown().await.unwrap();
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Replacing {
    order: u32,
}

impl TaskSpec for Replacing {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_503;
    const NAME: &'static str = "test.submit-all.replacing";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const UNIQUE: bool = true;
    const UNIQUE_PERIOD: Option<Duration> = Some(Duration::from_secs(3600));
    const UNIQUE_CONFLICT: UniqueConflict = UniqueConflict::Replace;

    fn unique_key(&self) -> Option<String> {
        Some(format!("submit-all:{}", self.order))
    }
}

impl NormalTask for Replacing {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Briefly {
    order: u32,
}

impl TaskSpec for Briefly {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_504;
    const NAME: &'static str = "test.submit-all.briefly";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const UNIQUE: bool = true;
    const UNIQUE_PERIOD: Option<Duration> = Some(Duration::from_millis(1));

    fn unique_key(&self) -> Option<String> {
        Some(format!("submit-all:{}", self.order))
    }
}

impl NormalTask for Briefly {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

/// 不领取的队列：批里的记录停在 `Queued`，状态变化只来自唯一键处置。
async fn admitting(fixture: &DatabaseFixture) -> Host {
    let mut settings = super::service_support::settings();
    settings.queues = vec![QueueSettings::new(DEFAULT_TASK_QUEUE, 1).with_consume(false)];
    Host::with_settings(Arc::new(fixture.store.clone()), 1, settings).await
}

/// 声明 `unique_on_conflict = "replace"` 时，同键新批取消前一批尚未开始执行的记录且其余记录不受影响，被取消的句柄读到 `Cancelled`。
#[tokio::test]
async fn submit_all_applies_the_declared_replace_to_a_pending_holder() {
    let fixture = DatabaseFixture::new().await;
    let host = admitting(&fixture).await;
    host.service.register_normal::<Replacing>().unwrap();
    let first = host
        .service
        .submit_all([Replacing { order: 1 }, Replacing { order: 2 }])
        .await
        .unwrap();
    for handle in &first {
        assert_eq!(handle.status().await.unwrap(), TaskStatus::Queued);
    }
    let second = host
        .service
        .submit_all([Replacing { order: 1 }])
        .await
        .unwrap();
    assert_ne!(second[0].id(), first[0].id());
    assert_eq!(first[0].status().await.unwrap(), TaskStatus::Cancelled);
    assert_eq!(first[1].status().await.unwrap(), TaskStatus::Queued);
    assert_eq!(second[0].status().await.unwrap(), TaskStatus::Queued);
    let third = host
        .service
        .submit_all([Replacing { order: 2 }])
        .await
        .unwrap();
    assert_eq!(first[1].status().await.unwrap(), TaskStatus::Cancelled);
    assert_eq!(third[0].status().await.unwrap(), TaskStatus::Queued);
    host.service.shutdown().await.unwrap();
}

/// 声明的一毫秒窗口按存储时钟到期：窗口过后同键的新批接纳出新记录，持有者本身仍是 `Queued`。
#[tokio::test]
async fn submit_all_stores_the_declared_unique_window() {
    let fixture = DatabaseFixture::new().await;
    let host = admitting(&fixture).await;
    host.service.register_normal::<Briefly>().unwrap();
    let first = host
        .service
        .submit_all([Briefly { order: 1 }])
        .await
        .unwrap();
    let holder = first[0].id();
    until_async(async || {
        let admitted = host
            .service
            .submit_all([Briefly { order: 1 }])
            .await
            .unwrap();
        admitted[0].id() != holder
    })
    .await;
    assert_eq!(first[0].status().await.unwrap(), TaskStatus::Queued);
    host.service.shutdown().await.unwrap();
}
