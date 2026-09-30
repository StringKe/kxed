use super::{ClaimCandidate, WindowKey};
use crate::storage::sql::driver::{Dialect, Driver};
use crate::storage::sql::SqlTaskStore;
use crate::storage::{StoredTaskType, TaskAdmission, TaskClaim, TaskStore, TaskStoreError};
use crate::{TaskFuture, TaskId};
use bytes::Bytes;
use kxed_core::audit::{Actor, ActorIdKind};
use sea_orm::sea_query::{Cond, SelectStatement};
use sea_orm::{ConnectOptions, Database, DatabaseTransaction, Statement};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

const PAGE: Duration = Duration::from_millis(100);

/// 每页取候选前等一个慢库往返，且每页只放行一条，领取要翻很多页才能领满。
struct SlowPages(Arc<dyn Driver>);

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
            tokio::time::sleep(PAGE).await;
            self.0
                .candidates(store, transaction, eligible, keys, 1)
                .await
        })
    }
}

fn task_type() -> StoredTaskType {
    StoredTaskType {
        kind: 100,
        identity: "claim_paging_test".into(),
        version: 1,
    }
}

fn admission() -> TaskAdmission {
    TaskAdmission {
        id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
        task_type: task_type(),
        input: Bytes::from_static(b"input"),
        due_unix_millis: 0,
        scheduled: false,
        idempotency: None,
        fingerprint: *blake3::hash(b"input").as_bytes(),
        actor: Actor::system(),
    }
}

fn claim(limit: usize) -> TaskClaim {
    TaskClaim {
        owner: [1; 16],
        declarations: vec![task_type()],
        limit,
        lease_for: Duration::from_secs(30),
    }
}

/// 翻页超过预算的领取事务提交已领到的租约并交回调用方，不在一个事务里持锁翻完全部页；余下的由下一次领取接着领。
#[tokio::test]
async fn a_claim_transaction_commits_what_it_has_once_paging_exceeds_its_budget() {
    let directory = tempfile::tempdir().unwrap();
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
    let store = SqlTaskStore::new(database, "kxed", ActorIdKind::BigInt)
        .await
        .unwrap();
    let admitted = futures_util::future::join_all((0..400).map(|_| store.admit(admission())))
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(admitted.len(), 400);
    let slow = SqlTaskStore {
        driver: Arc::new(SlowPages(store.driver.clone())),
        ..store.clone()
    };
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
    assert!(second
        .iter()
        .all(|record| !first.contains(&record.admission.id)));
}
