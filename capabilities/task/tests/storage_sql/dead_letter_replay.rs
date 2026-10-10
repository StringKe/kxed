use super::faults::FaultStore;
use super::service_support::{settings, until_async, STORAGE_SETTLE, UNTESTED_LEASE};
use super::support::DatabaseFixture;
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_core::plugin::PluginManager;
use kxed_core::AppCtxAccess as _;
use kxed_task::storage::{StoredTaskType, TaskAdmission, TaskClaim, TaskStore, TaskStoreError};
use kxed_task::{
    DeadLetterCursor, DeadLetterQuery, DeadLetterReplay, NormalTask, TaskControlError, TaskCtx,
    TaskId, TaskMode, TaskPriority, TaskService, TaskSpec, TaskStatus, MAX_DEAD_LETTER_PAGE,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Default)]
struct Cure(AtomicBool);

#[derive(Clone, Serialize, Deserialize)]
struct Fated(u32);

impl TaskSpec for Fated {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_431;
    const IDENTITY: &'static str = "test.dead-letter.fated";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const DEAD_LETTER: bool = true;
}

impl NormalTask for Fated {
    async fn run(self, context: &TaskCtx) -> Result<(), String> {
        let cure = context.app().state::<Cure>().expect("cure state");
        if cure.0.load(Ordering::Acquire) {
            return Ok(());
        }
        Err("fated".to_owned())
    }
}

async fn host(fixture: &DatabaseFixture) -> (TaskService, Arc<Cure>, PluginManager) {
    host_on(Arc::new(fixture.store.clone())).await
}

async fn host_on(store: Arc<dyn TaskStore>) -> (TaskService, Arc<Cure>, PluginManager) {
    let mut manager = PluginManager::new();
    let cure = manager.provide(Cure::default()).unwrap();
    let service = TaskService::with_storage(settings(), manager.app_state(), store)
        .await
        .unwrap();
    service.register_normal::<Fated>().unwrap();
    (service, cure, manager)
}

/// 死信时刻按存储时钟的毫秒记录；等时钟走过当前毫秒，后进死信的记录才排在后面。
async fn tick(fixture: &DatabaseFixture) {
    let now = fixture.store.clock().await.unwrap();
    until_async(async || fixture.store.clock().await.unwrap() > now).await;
}

/// 等 `id` 的 Task 结算，返回它的终态。
async fn settle(service: &TaskService, id: TaskId) -> TaskStatus {
    let handle = service.lookup::<Fated>(id).await.unwrap();
    tokio::time::timeout(STORAGE_SETTLE, super::service_support::settled(&handle))
        .await
        .unwrap()
        .unwrap();
    handle.status().await.unwrap()
}

/// 提交一条必然失败的 `Fated` 并等它进死信。
async fn doom(service: &TaskService, fixture: &DatabaseFixture, seed: u32) -> TaskId {
    let handle = service.submit(Fated(seed)).await.unwrap();
    assert_eq!(settle(service, handle.id()).await, TaskStatus::Dead);
    tick(fixture).await;
    handle.id()
}

/// 本 binary 不认识的声明不会被领取；输入是解不开的字节，重放读到它时只能失败。
async fn bury_corrupt(fixture: &DatabaseFixture) -> TaskId {
    let task_type = StoredTaskType {
        kind: 44_439,
        identity: "test.dead-letter.corrupt".into(),
        version: 1,
    };
    let id = TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes());
    let store = &fixture.store;
    store
        .admit(TaskAdmission {
            id,
            task_type: task_type.clone(),
            input: Bytes::from_static(b"not an envelope"),
            due_unix_millis: 0,
            scheduled: false,
            idempotency: None,
            fingerprint: *blake3::hash(b"not an envelope").as_bytes(),
            actor: Actor::system(),
            priority: TaskPriority::Normal,
            trace: None,
        })
        .await
        .unwrap();
    let claimed = store
        .claim(TaskClaim {
            owner: [9; 16],
            declarations: vec![task_type],
            limit: 1,
            lease_for: UNTESTED_LEASE,
        })
        .await
        .unwrap();
    let lease = claimed.into_iter().next().unwrap().lease.unwrap();
    let finish = store.finish(lease, TaskStatus::Dead, "dead".into(), UNTESTED_LEASE);
    assert!(finish.await.unwrap());
    tick(fixture).await;
    id
}

/// 从 `query.after` 逐页重放到 `next` 为 `None`，返回合并结果与调用次数。
async fn replay_round(service: &TaskService, query: DeadLetterQuery) -> (DeadLetterReplay, usize) {
    let mut merged = DeadLetterReplay::default();
    let mut after: Option<DeadLetterCursor> = query.after;
    for calls in 1..=16 {
        let page = service
            .requeue_dead_letters(DeadLetterQuery {
                after,
                ..query.clone()
            })
            .await
            .unwrap();
        merged.requeued.extend(page.requeued);
        merged.failed.extend(page.failed);
        if page.next.is_none() {
            return (merged, calls);
        }
        after = page.next;
    }
    panic!("the replay round did not end within 16 pages");
}

/// 恰好满一页时 `next` 仍是 `Some`，下一页为空才结束；每条死信只重放一次。
#[tokio::test]
async fn an_exactly_full_page_ends_on_the_following_empty_page() {
    let fixture = DatabaseFixture::new().await;
    let (service, cure, _manager) = host(&fixture).await;
    let dead = [
        doom(&service, &fixture, 1).await,
        doom(&service, &fixture, 2).await,
    ];
    cure.0.store(true, Ordering::Release);
    let query = DeadLetterQuery {
        limit: 2,
        ..DeadLetterQuery::default()
    };
    let (replay, calls) = replay_round(&service, query).await;
    assert!(calls >= 2, "a full page must point at a next page");
    let replayed: Vec<TaskId> = replay.requeued.iter().map(|(old, _)| *old).collect();
    assert_eq!(replayed, dead);
    assert!(replay.failed.is_empty());
    for (_, replacement) in replay.requeued {
        settle(&service, replacement).await;
    }
    service.shutdown().await.unwrap();
}

/// 跨页重放时解不开的死信记进 `failed`，其余照常重放；重放后再次进死信的记录留给下一轮。
#[tokio::test]
async fn a_broken_letter_fails_alone_and_refailures_wait_for_the_next_round() {
    let fixture = DatabaseFixture::new().await;
    let (service, _cure, _manager) = host(&fixture).await;
    let first = doom(&service, &fixture, 1).await;
    let broken = bury_corrupt(&fixture).await;
    let last = doom(&service, &fixture, 2).await;
    let query = DeadLetterQuery {
        limit: 2,
        ..DeadLetterQuery::default()
    };
    let (replay, calls) = replay_round(&service, query.clone()).await;
    assert!(calls >= 2, "three letters do not fit one page of two");
    let replayed: Vec<TaskId> = replay.requeued.iter().map(|(old, _)| *old).collect();
    assert_eq!(replayed, [first, last]);
    assert_eq!(
        replay.failed,
        [(
            broken,
            TaskControlError::Storage(TaskStoreError::CorruptRecord)
        )]
    );
    for (_, replacement) in &replay.requeued {
        assert_eq!(settle(&service, *replacement).await, TaskStatus::Dead);
    }
    let (again, _) = replay_round(&service, query).await;
    let mut replacements: Vec<TaskId> = replay.requeued.iter().map(|(_, new)| *new).collect();
    let mut replayed: Vec<TaskId> = again.requeued.iter().map(|(old, _)| *old).collect();
    replacements.sort();
    replayed.sort();
    assert_eq!(replayed, replacements, "{again:?}");
    assert_eq!(again.failed.len(), 1);
    service.shutdown().await.unwrap();
}

/// 存储时钟比应用主机慢一小时：这一轮的边界取存储时钟，重放后再次失败的死信不在同一轮的后续页里。
#[tokio::test]
async fn a_round_follows_the_storage_clock_when_the_application_clock_runs_ahead() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store
        .storage_clock_lag_millis
        .store(3_600_000, Ordering::Release);
    let (service, _cure, _manager) = host_on(store.clone()).await;
    let dead = [
        doom(&service, &fixture, 1).await,
        doom(&service, &fixture, 2).await,
    ];
    let mut query = DeadLetterQuery {
        limit: 1,
        ..DeadLetterQuery::default()
    };
    for letter in dead {
        let page = service.requeue_dead_letters(query.clone()).await.unwrap();
        let [(old, replacement)] = page.requeued[..] else {
            panic!("one letter per page: {page:?}");
        };
        assert_eq!(old, letter);
        assert_eq!(settle(&service, replacement).await, TaskStatus::Dead);
        query.after = page.next;
    }
    let last = service.requeue_dead_letters(query).await.unwrap();
    assert_eq!(
        last,
        DeadLetterReplay::default(),
        "re-failures joined the round"
    );
    service.shutdown().await.unwrap();
}

/// 存储在页中途不可用时整次调用返回错误，不当成单条失败接着推进；同一个 `query` 重来只重放剩下的死信。
#[tokio::test]
async fn a_storage_outage_mid_page_fails_the_call_and_the_retry_resumes() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let (service, cure, _manager) = host_on(store.clone()).await;
    let dead = [
        doom(&service, &fixture, 1).await,
        doom(&service, &fixture, 2).await,
        doom(&service, &fixture, 3).await,
    ];
    cure.0.store(true, Ordering::Release);
    let query = DeadLetterQuery::default();
    store.requeues_before_failure.store(1, Ordering::Release);
    assert_eq!(
        service.requeue_dead_letters(query.clone()).await,
        Err(TaskControlError::Storage(TaskStoreError::Unavailable))
    );
    store
        .requeues_before_failure
        .store(usize::MAX, Ordering::Release);
    let (replay, _) = replay_round(&service, query).await;
    let replayed: Vec<TaskId> = replay.requeued.iter().map(|(old, _)| *old).collect();
    assert_eq!(replayed, dead[1..]);
    assert!(replay.failed.is_empty());
    service.shutdown().await.unwrap();
}

/// 页大小与清理的 id 数越界是调用方错误，不是存储损坏。
#[tokio::test]
async fn out_of_range_pages_are_caller_errors() {
    let fixture = DatabaseFixture::new().await;
    let (service, _cure, _manager) = host(&fixture).await;
    for limit in [0, MAX_DEAD_LETTER_PAGE + 1] {
        let query = DeadLetterQuery {
            limit,
            ..DeadLetterQuery::default()
        };
        assert_eq!(
            service.dead_letters(query.clone()).await,
            Err(TaskControlError::InvalidLimit)
        );
        assert_eq!(
            service.requeue_dead_letters(query).await,
            Err(TaskControlError::InvalidLimit)
        );
    }
    let widest = DeadLetterQuery {
        limit: MAX_DEAD_LETTER_PAGE,
        ..DeadLetterQuery::default()
    };
    assert!(service
        .dead_letters(widest)
        .await
        .unwrap()
        .letters
        .is_empty());
    let ids = (0..=MAX_DEAD_LETTER_PAGE)
        .map(|_| TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()))
        .collect::<Vec<_>>();
    assert_eq!(service.purge_dead(ids[1..].to_vec()).await, Ok(0));
    assert_eq!(
        service.purge_dead(ids).await,
        Err(TaskControlError::InvalidLimit)
    );
    service.shutdown().await.unwrap();
}
