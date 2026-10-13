use crate::service::{Maintenance, QueueControlError, QueueState};
use crate::{
    NormalTask, TaskCtx, TaskMode, TaskService, TaskSettings, TaskSpec, TaskStatus,
    DEFAULT_TASK_QUEUE,
};
use kxed_core::testing::EVENT_LIMIT;
use std::time::Duration;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Held;

impl TaskSpec for Held {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_481;
    const NAME: &'static str = "test.queue-control.held";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const QUEUE: &'static str = "held";
}

impl NormalTask for Held {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Witness;

impl TaskSpec for Witness {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_482;
    const NAME: &'static str = "test.queue-control.witness";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for Witness {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

fn service() -> TaskService {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<Held>().unwrap();
    service.register_normal::<Witness>().unwrap();
    service
}

async fn queue(service: &TaskService, name: &str) -> QueueState {
    let states = service.queue_states().await.unwrap();
    states.into_iter().find(|state| state.name == name).unwrap()
}

#[cfg(feature = "storage-sqlite")]
async fn settled(mut ready: impl FnMut() -> bool) {
    let wait = async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(EVENT_LIMIT, wait)
        .await
        .expect("the control state did not settle");
}

/// 另一个队列的 Task 后提交却先跑完，是「暂停的队列没有开始执行」的因果见证；恢复后排队的那一条照常完成。
#[tokio::test]
async fn a_paused_queue_starts_nothing_until_it_is_resumed() {
    let service = service();
    service.pause_queue("held").await.unwrap();
    let held = service.submit(Held).await.unwrap();
    let witness = service.submit(Witness).await.unwrap();
    tokio::time::timeout(EVENT_LIMIT, witness.output())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(held.status().await.unwrap(), TaskStatus::Queued);
    let state = queue(&service, "held").await;
    assert!(state.paused && state.paused_until.is_none());
    assert!(!queue(&service, DEFAULT_TASK_QUEUE).await.paused);
    service.resume_queue("held").await.unwrap();
    tokio::time::timeout(EVENT_LIMIT, held.output())
        .await
        .unwrap()
        .unwrap();
    assert!(!queue(&service, "held").await.paused);
    service.shutdown().await.unwrap();
}

/// 带期限的暂停不需要 resume：到期后后台循环把队列放开，暂停期间提交的 Task 随之执行。
#[tokio::test]
async fn a_timed_pause_ends_by_itself() {
    let service = service();
    let shortest = Duration::from_millis(1);
    service.pause_queue_for("held", shortest).await.unwrap();
    let held = service.submit(Held).await.unwrap();
    tokio::time::timeout(EVENT_LIMIT, held.output())
        .await
        .unwrap()
        .unwrap();
    assert!(!queue(&service, "held").await.paused);
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn concurrency_overrides_are_bounded_and_can_be_withdrawn() {
    let service = service();
    let limit = service.settings().running_concurrency;
    let configured = Some(service.settings().queue_concurrency("held"));
    service
        .set_queue_concurrency("held", Some(1))
        .await
        .unwrap();
    let narrowed = queue(&service, "held").await;
    assert_eq!(narrowed.concurrency, Some(1));
    assert_eq!(narrowed.configured, configured);
    for invalid in [0, limit + 1] {
        assert_eq!(
            service.set_queue_concurrency("held", Some(invalid)).await,
            Err(QueueControlError::InvalidConcurrency { limit })
        );
    }
    service.set_queue_concurrency("held", None).await.unwrap();
    assert_eq!(queue(&service, "held").await.concurrency, configured);
    service.shutdown().await.unwrap();
}

/// 写错的名字在写入之前被拒绝并列出已知队列，不会留下一条谁也不认的控制行。
#[tokio::test]
async fn unknown_queues_and_invalid_durations_are_refused() {
    let service = service();
    let unknown = service.pause_queue("hled").await.unwrap_err();
    assert!(
        matches!(&unknown, QueueControlError::UnknownQueue { name, known }
            if name == "hled" && known.contains("held") && known.contains(DEFAULT_TASK_QUEUE)),
        "{unknown}"
    );
    assert_eq!(service.resume_queue("hled").await, Err(unknown));
    assert_eq!(
        service.pause_queue_for("held", Duration::ZERO).await,
        Err(QueueControlError::InvalidDuration)
    );
    let states = service.queue_states().await.unwrap();
    assert!(states.iter().all(|state| !state.paused));
    let names: Vec<&str> = states.iter().map(|state| state.name.as_str()).collect();
    assert_eq!(names, [DEFAULT_TASK_QUEUE, "held"]);
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn maintenance_state_round_trips_and_does_not_pause_queues() {
    let service = service();
    assert_eq!(service.maintenance().await, Ok(None));
    let secret = "let-me-in-0123456789";
    let down = Maintenance::new()
        .with_retry_after(60)
        .with_message("back at 10:00")
        .with_bypass_secret(secret)
        .unwrap();
    service.set_maintenance(Some(down.clone())).await.unwrap();
    let stored = service.maintenance().await.unwrap().unwrap();
    assert_eq!(stored, down);
    let token = Maintenance::bypass_token(secret);
    assert_eq!(
        stored.bypass_digest(),
        Some(*blake3::hash(&token).as_bytes())
    );
    assert!(!format!("{stored:?}").contains(secret));
    let oversized = Maintenance::new().with_message("x".repeat(2048));
    assert_eq!(
        service.set_maintenance(Some(oversized)).await,
        Err(QueueControlError::MaintenanceTooLarge)
    );
    let states = service.queue_states().await.unwrap();
    assert!(states.iter().all(|state| !state.paused));
    service.set_maintenance(None).await.unwrap();
    assert_eq!(service.maintenance().await, Ok(None));
    service.shutdown().await.unwrap();
}

/// 放行入口在限流之外，口令只能是够长、不需要 URL 编码的词；不合规的口令写不进维护状态。
#[test]
fn bypass_secrets_must_be_long_url_safe_words() {
    let accepted = |secret: &str| Maintenance::new().with_bypass_secret(secret).is_ok();
    assert!(accepted("open-sesame_0123456789"));
    assert!(accepted(&"a".repeat(128)));
    for refused in [
        "a".repeat(15),
        "a".repeat(129),
        "open sesame 0123456789".to_owned(),
        "open/sesame/0123456789".to_owned(),
        "ÖffneDichSesam0123456".to_owned(),
    ] {
        assert_eq!(
            Maintenance::new().with_bypass_secret(&refused),
            Err(QueueControlError::InvalidBypassSecret),
            "{refused}"
        );
    }
}

/// 两个 service 各有自己的连接，只共用存储：一边写下的暂停与维护状态，另一边靠自己的后台循环读到并应用。
#[cfg(feature = "storage-sqlite")]
#[tokio::test]
async fn control_state_written_by_one_process_reaches_the_others_through_the_store() {
    use crate::storage::{SqlTaskStore, SqlTaskStoreConfig};
    use kxed_core::testing::UNTESTED_LEASE;

    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("tasks.sqlite");
    let config = SqlTaskStoreConfig {
        url: format!("sqlite://{}?mode=rwc", file.display()).into(),
        ..SqlTaskStoreConfig::default()
    };
    async fn open(config: &SqlTaskStoreConfig) -> (TaskService, SqlTaskStore) {
        let store = SqlTaskStore::connect(config).await.unwrap();
        let (settings, state) = (TaskSettings::default(), Default::default());
        let service = TaskService::with_sql_storage(settings, state, store.clone());
        (service.await.unwrap(), store)
    }
    let (writer, writer_store) = open(&config).await;
    let (reader, reader_store) = open(&config).await;
    let slots = &reader.inner.runtime.queue_slots;
    writer
        .pause_queue_for(DEFAULT_TASK_QUEUE, UNTESTED_LEASE)
        .await
        .unwrap();
    let down = Maintenance::new().with_retry_after(30);
    writer.set_maintenance(Some(down.clone())).await.unwrap();
    settled(|| slots.available(DEFAULT_TASK_QUEUE) == 0).await;
    let paused = queue(&reader, DEFAULT_TASK_QUEUE).await;
    assert!(paused.paused && paused.paused_until.is_some());
    assert_eq!(reader.maintenance().await, Ok(Some(down)));
    writer.resume_queue(DEFAULT_TASK_QUEUE).await.unwrap();
    settled(|| slots.available(DEFAULT_TASK_QUEUE) > 0).await;
    writer.shutdown().await.unwrap();
    reader.shutdown().await.unwrap();
    writer_store.close().await.unwrap();
    reader_store.close().await.unwrap();
}
