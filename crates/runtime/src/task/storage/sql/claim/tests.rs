use super::{ClaimCandidate, WindowKey};
use crate::task::storage::sql::SqlTaskStore;
use crate::task::storage::sql::driver::{Dialect, Driver};
use crate::task::storage::{StoredTaskType, TaskAdmission, TaskClaim, TaskStore, TaskStoreError};
use crate::task::{TaskFuture, TaskId};
use bytes::Bytes;
use kxed_core::audit::{Actor, ActorIdKind};
use sea_orm::sea_query::{Cond, SelectStatement};
use sea_orm::{ConnectOptions, Database, DatabaseTransaction, Statement};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

const PAGE: Duration = Duration::from_millis(100);

/// 每页取候选前等一个慢库往返，且每页只放行一条，领取要翻很多页才能领满。
struct SlowPages(Arc<dyn Driver>, Duration);

impl Driver for SlowPages {
    fn dialect(&self) -> &'static Dialect {
        self.0.dialect()
    }

    fn row_locks(&self) -> bool {
        self.0.row_locks()
    }

    fn bounded_window_arms(&self) -> bool {
        self.0.bounded_window_arms()
    }

    fn limited(&self, query: &SelectStatement, limit: u64) -> Statement {
        self.0.limited(query, limit)
    }

    fn catalog(&self, tables: &str, indexes: &str) -> String {
        self.0.catalog(tables, indexes)
    }

    fn columns(&self, tables: &[&str], columns: &[&str]) -> String {
        self.0.columns(tables, columns)
    }

    fn candidates<'a>(
        &'a self,
        store: &'a SqlTaskStore,
        transaction: &'a DatabaseTransaction,
        eligible: Cond,
        keys: &'a [WindowKey],
        _limit: usize,
    ) -> TaskFuture<'a, Result<Vec<ClaimCandidate>, TaskStoreError>> {
        Box::pin(async move {
            tokio::time::sleep(self.1).await;
            self.0
                .candidates(store, transaction, eligible, keys, 1)
                .await
        })
    }
}

fn task_type() -> StoredTaskType {
    StoredTaskType {
        kind: 100,
        name: "claim_paging_test".into(),
        version: 1,
    }
}

fn admission() -> TaskAdmission {
    TaskAdmission {
        id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
        task_type: task_type(),
        input: Bytes::from_static(b"input"),
        due_unix_ms: 0,
        scheduled: false,
        idempotency: None,
        fingerprint: *blake3::hash(b"input").as_bytes(),
        actor: Actor::system(),
        priority: crate::task::TaskPriority::Normal,
        trace: None,
        exclusive: None,
        unique: None,
    }
}

fn claim(limit: usize) -> TaskClaim {
    TaskClaim {
        owner: [1; 16],
        declarations: vec![task_type()],
        limit,
        lease_for: Duration::from_secs(30),
        limits: Vec::new(),
    }
}

async fn store(directory: &tempfile::TempDir) -> SqlTaskStore {
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tasks.sqlite").display()
    );
    let mut options = ConnectOptions::new(url);
    options.max_connections(2).sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    SqlTaskStore::migrate(&database, ActorIdKind::BigInt)
        .await
        .unwrap();
    SqlTaskStore::new(database, "kxed", ActorIdKind::BigInt)
        .await
        .unwrap()
}

fn paged(store: &SqlTaskStore, delay: Duration) -> SqlTaskStore {
    SqlTaskStore {
        driver: Arc::new(SlowPages(store.driver.clone(), delay)),
        ..store.clone()
    }
}

/// 每页仅放行窗口首条候选：领取 2 条时首页取第 1 名，次页沿 `(priority, due, id)` 游标跨过各分支取第 `WINDOW * 2 + 1` 名，验证游标不漏不重。
#[tokio::test]
async fn the_window_cursor_pages_through_priority_arms_in_claim_order() {
    use crate::task::TaskPriority::{High, Low, Normal};
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory).await;
    let mut remaining = Vec::new();
    for (index, priority) in [Low, Normal, High].into_iter().cycle().take(30).enumerate() {
        let task = TaskAdmission {
            priority,
            scheduled: index % 2 == 0,
            due_unix_ms: 1 + (index % 7) as i64,
            ..admission()
        };
        let rank = (priority.code(), task.due_unix_ms, task.id.to_string());
        store.admit(task.clone()).await.unwrap();
        remaining.push((rank, task.id));
    }
    remaining.sort();
    let paged = paged(&store, Duration::ZERO);
    let window = 2 * super::WINDOW;
    while !remaining.is_empty() {
        let mut expected = vec![remaining[0].1];
        if remaining.len() > window {
            expected.push(remaining[window].1);
        }
        let claimed: Vec<_> = paged
            .claim(claim(2))
            .await
            .unwrap()
            .iter()
            .map(|record| record.admission.id)
            .collect();
        assert_eq!(claimed, expected);
        remaining.retain(|(_, id)| !claimed.contains(id));
    }
}

/// 翻页超过预算的领取事务提交已领到的租约并交回调用方，不在一个事务里持锁翻完全部页；余下的由下一次领取接着领。
#[tokio::test]
async fn a_claim_transaction_commits_what_it_has_once_paging_exceeds_its_budget() {
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory).await;
    let admitted = futures_util::future::join_all((0..400).map(|_| store.admit(admission())))
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(admitted.len(), 400);
    let slow = paged(&store, PAGE);
    let limit = 5;
    let first = slow.claim(claim(limit)).await.unwrap();
    assert!(
        !first.is_empty() && first.len() < limit,
        "one claim paged {} tasks past its budget",
        first.len()
    );
    let second = slow.claim(claim(limit)).await.unwrap();
    assert!(!second.is_empty());
    let first = first
        .iter()
        .map(|record| record.admission.id)
        .collect::<HashSet<_>>();
    assert!(
        second
            .iter()
            .all(|record| !first.contains(&record.admission.id))
    );
}
