use super::result;
use kxed_core::testing::UNTESTED_DEADLINE;
use kxed_runtime::task::storage::{Inspection, TaskLease, TaskStore, TaskStoreError};
use kxed_runtime::task::{TaskId, TaskStatus};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const VERIFY_WORKERS: u64 = 8;
const VERIFY: Duration = Duration::from_secs(5);
pub(super) const RETENTION: Duration = Duration::from_secs(300);
const MAX_CANCEL_BUDGET_MS: u64 = 500;
const MAX_SETTLED_BATCH: u64 = 256;

#[derive(Default)]
pub(super) struct Tally {
    pub correct: AtomicU64,
    pub missing: AtomicU64,
    pub wrong: AtomicU64,
    pub failed: AtomicU64,
    pub cancelled: AtomicU64,
}

impl Tally {
    pub fn inspected(&self, id: TaskId, outcome: Result<Inspection, TaskStoreError>) {
        let counter = match outcome {
            Ok(Inspection::Found(snapshot))
                if snapshot.status == TaskStatus::Succeeded
                    && snapshot.result == Some(result(id)) =>
            {
                &self.correct
            }
            Ok(Inspection::Found(_)) => &self.wrong,
            Ok(Inspection::Expired { .. } | Inspection::Absent) => &self.missing,
            Err(_) => &self.failed,
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    pub fn settled(&self, expected: &[TaskId], outcome: Result<Vec<TaskId>, TaskStoreError>) {
        let counter = match outcome {
            Ok(settled) if settled == expected => &self.correct,
            Ok(_) => &self.wrong,
            Err(_) => &self.failed,
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    pub fn get(counter: &AtomicU64) -> u64 {
        counter.load(Ordering::Relaxed)
    }

    pub fn summary(&self) -> String {
        format!(
            "correct={} missing={} wrong={} failed={} cancelled={}",
            Self::get(&self.correct),
            Self::get(&self.missing),
            Self::get(&self.wrong),
            Self::get(&self.failed),
            Self::get(&self.cancelled)
        )
    }
}

struct Rng(u64);

impl Rng {
    fn seeded() -> Self {
        Self(uuid::Uuid::new_v4().as_u128() as u64 | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: u64) -> usize {
        usize::try_from(self.next() % bound).unwrap()
    }
}

pub(super) async fn cancelling(
    store: Arc<dyn TaskStore>,
    leases: Arc<Vec<TaskLease>>,
    stop: Arc<AtomicBool>,
    tally: Arc<Tally>,
) {
    let mut rng = Rng::seeded();
    while !stop.load(Ordering::Relaxed) {
        let budget = Duration::from_millis(rng.next() % (MAX_CANCEL_BUDGET_MS + 1));
        let lease = leases[rng.below(leases.len() as u64)];
        match rng.next() % 4 {
            0 => {
                let _ = tokio::time::timeout(budget, store.health()).await;
            }
            // 租约对应的记录已结束，finish 只会开事务、更新 0 行再提交；暂停中取消它会截断在途的 BEGIN。
            1 => {
                let finish =
                    store.finish(lease, TaskStatus::Succeeded, result(lease.id), RETENTION);
                if let Ok(outcome) = tokio::time::timeout(budget, finish).await {
                    tally.settled(
                        &[],
                        outcome.map(|updated| if updated { vec![lease.id] } else { Vec::new() }),
                    );
                }
            }
            // IN 列表长度随机且种类超过语句缓存容量，暂停中的连接要反复 prepare；不存在的 id 也算已结束。
            2 => {
                let mut expected: Vec<TaskId> = (0..rng.below(MAX_SETTLED_BATCH) + 1)
                    .map(|_| leases[rng.below(leases.len() as u64)].id)
                    .collect();
                expected.push(TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()));
                match tokio::time::timeout(budget, store.settled_among(expected.clone())).await {
                    Ok(outcome) => tally.settled(&expected, outcome),
                    Err(_) => {
                        tally.cancelled.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            _ => {
                let id = lease.id;
                match tokio::time::timeout(budget, store.inspect(id)).await {
                    Ok(outcome) => tally.inspected(id, outcome),
                    Err(_) => {
                        tally.cancelled.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        }
    }
}

pub(super) async fn verify(store: Arc<dyn TaskStore>, ids: Arc<Vec<TaskId>>) -> Tally {
    let tally = Arc::new(Tally::default());
    let deadline = tokio::time::Instant::now() + VERIFY;
    let workers: Vec<_> = (0..VERIFY_WORKERS)
        .map(|_| {
            let (store, ids, tally) = (store.clone(), ids.clone(), tally.clone());
            tokio::spawn(async move {
                let mut rng = Rng::seeded();
                while tokio::time::Instant::now() < deadline {
                    let id = ids[rng.below(ids.len() as u64)];
                    // 只防止挂死；超时计为失败，不作为取消。
                    let outcome = tokio::time::timeout(UNTESTED_DEADLINE, store.inspect(id))
                        .await
                        .unwrap_or(Err(TaskStoreError::Unavailable));
                    tally.inspected(id, outcome);
                }
            })
        })
        .collect();
    for worker in workers {
        worker.await.unwrap();
    }
    Arc::into_inner(tally).unwrap()
}
