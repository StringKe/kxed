use super::*;
use crate::runtime::deadline_after;
use crate::storage::StoredTaskType;
use crate::storage::{SqlTaskStore, SqlTaskStoreConfig};
use crate::{InstalledTaskAdapter, LocalCronPlacement};
use bytes::Bytes;
use kxed_core::audit::Actor;
use std::time::Duration;

/// 停机时仍在通道里的接纳请求没有写入存储：调用方得到 `Closed`，不能是提交未知。
#[tokio::test]
async fn a_request_still_queued_at_shutdown_is_answered_as_closed() {
    let settings = Arc::new(TaskSettings::default());
    let shared = RuntimeShared::new(
        settings.clone(),
        InstalledTaskAdapter::local().inner(),
        Arc::new(LocalCronPlacement),
        Default::default(),
    );
    let config = SqlTaskStoreConfig {
        url: "sqlite::memory:".to_owned().into(),
        ..SqlTaskStoreConfig::default()
    };
    let store: Arc<dyn TaskStore> = Arc::new(SqlTaskStore::connect(&config).await.unwrap());
    let (signals, _notifications) = super::super::signals::Signals::new();
    let stop = StopToken::new();
    let (linked, receiver) = LinkedCancellation::new(&settings, stop.clone());
    let input = Bytes::from_static(b"linked");
    let admission = TaskAdmission {
        id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
        task_type: StoredTaskType {
            kind: 100,
            name: "linked_shutdown_test".into(),
            version: 1,
        },
        fingerprint: *blake3::hash(&input).as_bytes(),
        input,
        due_unix_millis: 0,
        scheduled: false,
        idempotency: None,
        actor: Actor::system(),
        priority: crate::TaskPriority::Normal,
        trace: None,
        exclusive: None,
        unique: None,
    };
    let token = CancellationToken::new();
    let deadline = deadline_after(Duration::from_secs(5));
    let reservation = linked.reserve(16, &token, deadline).await.unwrap();
    let inflight = InflightGuard::new(shared.inflight.clone(), shared.idle.clone());
    let reply = linked
        .admit(
            admission,
            TaskMode::Normal,
            token,
            deadline,
            reservation,
            inflight,
        )
        .unwrap();
    stop.cancel();
    run(receiver, store, shared.clone(), Arc::new(signals), stop)
        .await
        .unwrap();
    assert_eq!(reply.await.unwrap(), Err(TaskSubmitError::Closed));
    assert_eq!(
        shared.inflight.load(std::sync::atomic::Ordering::Acquire),
        0
    );
}
