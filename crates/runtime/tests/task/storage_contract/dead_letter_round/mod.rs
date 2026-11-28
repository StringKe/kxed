//! 死信按页重放的一轮边界：SQL 与 Redis 两个测试 binary 共用，存储只经 `Arc<dyn TaskStore>` 传入。

use crate::service_support::{settings, settled, until_async, STORAGE_SETTLE, UNTESTED_LEASE};
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_core::plugin::PluginManager;
use kxed_core::AppCtxAccess as _;
use kxed_runtime::task::storage::{
    DeadCount, StoredTaskType, TaskAdmission, TaskClaim, TaskStore, TaskStoreError,
};
use kxed_runtime::task::{
    DeadLetterCursor, DeadLetterQuery, DeadLetterReplay, NormalTask, TaskControlError, TaskCtx,
    TaskId, TaskMode, TaskPriority, TaskService, TaskSpec, TaskStatus,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

mod failing;
mod lagging;
use failing::FailingRequeue;
use lagging::Lagging;

#[derive(Default)]
pub struct Cure(pub AtomicBool);

#[derive(Clone, Serialize, Deserialize)]
struct Fated(u32);

impl TaskSpec for Fated {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_431;
    const NAME: &'static str = "test.dead-letter.fated";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const DEAD_LETTER: bool = true;
}

impl NormalTask for Fated {
    async fn run(self, ctx: &TaskCtx) -> Result<(), String> {
        let cure = ctx.app().state::<Cure>().expect("cure state");
        if cure.0.load(Ordering::Acquire) {
            return Ok(());
        }
        Err("fated".to_owned())
    }
}

pub async fn host(store: Arc<dyn TaskStore>) -> (TaskService, Arc<Cure>, PluginManager) {
    let mut manager = PluginManager::new();
    let cure = manager.provide(Cure::default()).unwrap();
    let service = TaskService::with_storage(settings(), manager.app_state(), store)
        .await
        .unwrap();
    service.register_normal::<Fated>().unwrap();
    (service, cure, manager)
}

/// 死信时刻按存储时钟的毫秒记录；等时钟走过当前毫秒，后进死信的记录才排在后面。
async fn tick(store: &dyn TaskStore) {
    let now = store.clock().await.unwrap();
    until_async(async || store.clock().await.unwrap() > now).await;
}

/// 等 `id` 的 Task 结算，返回它的终态。
pub async fn settle(service: &TaskService, id: TaskId) -> TaskStatus {
    let handle = service.lookup_task::<Fated>(id).await.unwrap();
    tokio::time::timeout(STORAGE_SETTLE, settled(&handle))
        .await
        .unwrap()
        .unwrap();
    handle.status().await.unwrap()
}

/// 提交一条必然失败的 `Fated` 并等它进死信。
pub async fn doom(service: &TaskService, store: &dyn TaskStore, seed: u32) -> TaskId {
    let handle = service.submit(Fated(seed)).await.unwrap();
    assert_eq!(settle(service, handle.id()).await, TaskStatus::Dead);
    tick(store).await;
    handle.id()
}

/// 本 binary 不认识的声明不会被领取；输入是解不开的字节，重放读到它时只能失败。
async fn bury_corrupt(store: &dyn TaskStore) -> TaskId {
    let task_type = StoredTaskType {
        kind: 44_439,
        name: "test.dead-letter.corrupt".into(),
        version: 1,
    };
    let id = TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes());
    store
        .admit(TaskAdmission {
            id,
            task_type: task_type.clone(),
            input: Bytes::from_static(b"not an envelope"),
            due_unix_ms: 0,
            scheduled: false,
            idempotency: None,
            fingerprint: *blake3::hash(b"not an envelope").as_bytes(),
            actor: Actor::system(),
            priority: TaskPriority::Normal,
            trace: None,
            exclusive: None,
            unique: None,
        })
        .await
        .unwrap();
    let claimed = store
        .claim(TaskClaim {
            owner: [9; 16],
            declarations: vec![task_type],
            limit: 1,
            lease_for: UNTESTED_LEASE,
            limits: Vec::new(),
        })
        .await
        .unwrap();
    let lease = claimed.into_iter().next().unwrap().lease.unwrap();
    let finish = store.finish(lease, TaskStatus::Dead, "dead".into(), UNTESTED_LEASE);
    assert!(finish.await.unwrap());
    tick(store).await;
    id
}

/// 从 `query.after` 逐页重放到 `next` 为 `None`，返回合并结果与调用次数。
pub async fn replay_round(
    service: &TaskService,
    query: DeadLetterQuery,
) -> (DeadLetterReplay, usize) {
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
        merged.replayed.extend(page.replayed);
        merged.failed.extend(page.failed);
        if page.next.is_none() {
            return (merged, calls);
        }
        after = page.next;
    }
    panic!("the replay round did not end within 16 pages");
}

/// 恰好满一页且后续无死信时 `next` 为 `None`，当轮在该页直接结束而不额外读取空页；每条死信仅重放一次。
pub async fn an_exactly_full_page_ends_the_round_without_an_empty_page(store: Arc<dyn TaskStore>) {
    let (service, cure, _manager) = host(store.clone()).await;
    let dead = [
        doom(&service, &*store, 1).await,
        doom(&service, &*store, 2).await,
    ];
    cure.0.store(true, Ordering::Release);
    let query = DeadLetterQuery {
        limit: 2,
        ..DeadLetterQuery::default()
    };
    let (replay, calls) = replay_round(&service, query).await;
    assert_eq!(
        calls, 1,
        "a full page with nothing after it ends the round without a next cursor"
    );
    let replayed: Vec<TaskId> = replay.replayed.iter().map(|(old, _)| *old).collect();
    assert_eq!(replayed, dead);
    assert!(replay.failed.is_empty());
    for (_, replacement) in replay.replayed {
        settle(&service, replacement).await;
    }
    service.shutdown().await.unwrap();
}

/// 跨页重放时解不开的死信记进 `failed`，其余照常重放；重放后再次进死信的记录留给下一轮。
pub async fn a_broken_letter_fails_alone_and_refailures_wait_for_the_next_round(
    store: Arc<dyn TaskStore>,
) {
    let (service, _cure, _manager) = host(store.clone()).await;
    let first = doom(&service, &*store, 1).await;
    let broken = bury_corrupt(&*store).await;
    let last = doom(&service, &*store, 2).await;
    let query = DeadLetterQuery {
        limit: 2,
        ..DeadLetterQuery::default()
    };
    let (replay, calls) = replay_round(&service, query.clone()).await;
    assert_eq!(
        calls, 2,
        "three letters take one full page of two and a last page of one"
    );
    let replayed: Vec<TaskId> = replay.replayed.iter().map(|(old, _)| *old).collect();
    assert_eq!(replayed, [first, last]);
    assert_eq!(
        replay.failed,
        [(
            broken,
            TaskControlError::Storage(TaskStoreError::CorruptRecord)
        )]
    );
    for (_, replacement) in &replay.replayed {
        assert_eq!(settle(&service, *replacement).await, TaskStatus::Dead);
    }
    let (again, calls) = replay_round(&service, query).await;
    assert_eq!(
        calls, 2,
        "the broken letter and two refailures take two pages again"
    );
    let mut replacements: Vec<TaskId> = replay.replayed.iter().map(|(_, new)| *new).collect();
    let mut replayed: Vec<TaskId> = again.replayed.iter().map(|(old, _)| *old).collect();
    replacements.sort();
    replayed.sort();
    assert_eq!(replayed, replacements, "{again:?}");
    assert_eq!(again.failed.len(), 1);
    service.shutdown().await.unwrap();
}

/// 一页处理到中途存储掉线：已重放的对照随结果返回，`interrupted` 给出错误，带 `next` 续跑只重放没处理的那条。
pub async fn an_interruption_inside_a_page_keeps_the_requeued_pairs(store: Arc<dyn TaskStore>) {
    let failing = FailingRequeue::after(store.clone(), 2);
    let (service, cure, _manager) = host(failing.clone()).await;
    let dead = [
        doom(&service, &*store, 1).await,
        doom(&service, &*store, 2).await,
        doom(&service, &*store, 3).await,
    ];
    cure.0.store(true, Ordering::Release);
    let query = DeadLetterQuery {
        limit: 3,
        ..DeadLetterQuery::default()
    };
    let page = service.requeue_dead_letters(query.clone()).await.unwrap();
    let replayed: Vec<TaskId> = page.replayed.iter().map(|(old, _)| *old).collect();
    assert_eq!(replayed, dead[..2]);
    assert_eq!(
        page.interrupted,
        Some(TaskControlError::Storage(TaskStoreError::Unavailable))
    );
    assert!(page.next.is_some(), "{page:?}");
    failing.heal();
    let rest = service
        .requeue_dead_letters(DeadLetterQuery {
            after: page.next,
            ..query
        })
        .await
        .unwrap();
    let replayed: Vec<TaskId> = rest.replayed.iter().map(|(old, _)| *old).collect();
    assert_eq!(replayed, dead[2..]);
    assert_eq!(rest.next, None);
    assert_eq!(rest.interrupted, None);
    for (_, replacement) in page.replayed.into_iter().chain(rest.replayed) {
        settle(&service, replacement).await;
    }
    service.shutdown().await.unwrap();
}

/// 后端的死信计数与缺省的逐页计数一致：清理过的不计入，解不开的死信同样按它的声明计入。
pub async fn the_dead_census_counts_what_the_pages_list(store: Arc<dyn TaskStore>) {
    let (service, _cure, _manager) = host(store.clone()).await;
    doom(&service, &*store, 1).await;
    let purged = doom(&service, &*store, 2).await;
    doom(&service, &*store, 3).await;
    bury_corrupt(&*store).await;
    assert_eq!(service.purge_dead([purged]).await.unwrap(), 1);
    let sorted = |mut counts: Vec<DeadCount>| {
        counts.sort_by_key(|count| count.key);
        counts
    };
    let census = sorted(store.dead_census().await.unwrap());
    let paged = sorted(Lagging(store.clone(), 0).dead_census().await.unwrap());
    assert_eq!(census, paged);
    let count = |key, name: &str, dead| DeadCount {
        key,
        name: name.to_owned(),
        version: 1,
        dead,
    };
    assert_eq!(
        census,
        [
            count(Fated::KEY, Fated::NAME, 2),
            count(44_439, "test.dead-letter.corrupt", 1)
        ]
    );
    service.shutdown().await.unwrap();
}

/// 存储时钟比应用主机慢一小时：这一轮的边界取存储时钟，重放后再次失败的死信不在同一轮的后续页里。
pub async fn a_round_follows_the_storage_clock_when_the_application_clock_runs_ahead(
    store: Arc<dyn TaskStore>,
) {
    let lagging: Arc<dyn TaskStore> = Arc::new(Lagging(store.clone(), 3_600_000));
    let (service, _cure, _manager) = host(lagging).await;
    let dead = [
        doom(&service, &*store, 1).await,
        doom(&service, &*store, 2).await,
    ];
    let mut query = DeadLetterQuery {
        limit: 1,
        ..DeadLetterQuery::default()
    };
    for (index, letter) in dead.into_iter().enumerate() {
        let page = service.requeue_dead_letters(query.clone()).await.unwrap();
        let [(old, replacement)] = page.replayed[..] else {
            panic!("one letter per page: {page:?}");
        };
        assert_eq!(old, letter);
        assert_eq!(settle(&service, replacement).await, TaskStatus::Dead);
        // 第二页读到这一轮的最后一条：第一页的替身已再次失败，但它不属于这一轮，`next` 不指向它。
        assert_eq!(
            page.next.is_some(),
            index == 0,
            "re-failures joined the round"
        );
        query.after = page.next;
    }
    service.shutdown().await.unwrap();
}
