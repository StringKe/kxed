//! 调用方事务内接纳的语句数：`emit(..).within(..)` 不带 key 时派生键在库里不存在，跳过同键预读。
//! 按 `DatabaseFixture` 选到的后端运行，task-sql 轮次因此在 PostgreSQL 与 MySQL 上各核对一次。

use super::support::{admission, connect, row_lock_fixture, DatabaseFixture};
use kxed_core::audit::ActorIdKind;
use kxed_core::testing::EVENT_LIMIT;
use kxed_task::storage::{
    within_one_transaction, BeginWrite as _, SqlTaskStore, TaskAdmission, TaskStore as _,
    TaskStoreError,
};
use std::sync::{Arc, Mutex};

const RECORDS: usize = 2;

fn is_identity_query(sql: &str) -> bool {
    ["pragma_database_list", "DATABASE()", "current_database()"]
        .iter()
        .any(|marker| sql.contains(marker))
}

/// 每条记录的语句数按 STORAGE.md「事务内接纳」：各后端都是 1 条插入，调用方给出幂等键时再多 1 条预读。
#[tokio::test]
async fn fresh_keys_skip_the_read_back_and_issue_the_documented_statements() {
    let fixture = DatabaseFixture::new().await;
    let mut business = connect(&fixture.url).await;
    let issued = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = issued.clone();
    business.set_metric_callback(move |info| {
        seen.lock().unwrap().push(info.statement.sql.clone());
    });
    let backend = business.get_database_backend();
    for (fresh_keys, preread) in [(true, 0), (false, 1)] {
        let transaction = business.begin_write().await.unwrap();
        let before = issued.lock().unwrap().len();
        within_one_transaction(fresh_keys, async {
            for _ in 0..RECORDS {
                let mut task = admission();
                task.idempotency = Some(*blake3::hash(task.id.as_bytes()).as_bytes());
                fixture
                    .store
                    .admit_within(&transaction, task)
                    .await
                    .unwrap();
            }
        })
        .await;
        let statements = issued.lock().unwrap()[before..].to_vec();
        transaction.rollback().await.unwrap();
        let identity = statements
            .iter()
            .filter(|sql| is_identity_query(sql))
            .count();
        assert_eq!(identity, 1, "{backend:?}: {statements:#?}");
        assert_eq!(
            statements.len(),
            1 + RECORDS * (1 + preread),
            "{backend:?} fresh_keys={fresh_keys}: {statements:#?}"
        );
    }
}

/// 两个 namespace 的调用方事务同时开着、交替接纳：插入只取插入意向锁，后接纳的一方不等先开的事务提交。
/// MySQL 的 REPEATABLE READ 下若常见路径先按不存在的键清理，间隙锁会让后一方等到锁等待超时或死锁。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL, MySQL or TiDB)"]
async fn open_caller_transactions_in_two_namespaces_admit_without_waiting_for_each_other() {
    let fixture = row_lock_fixture().await;
    let other_namespace = uuid::Uuid::new_v4().to_string();
    let other = SqlTaskStore::new(
        connect(&fixture.url).await,
        &other_namespace,
        ActorIdKind::BigInt,
    )
    .await
    .unwrap();
    let (first, second) = (connect(&fixture.url).await, connect(&fixture.url).await);
    let first = first.begin_write().await.unwrap();
    let second = second.begin_write().await.unwrap();
    let mut admitted = Vec::new();
    for _ in 0..8 {
        for (store, transaction) in [(&fixture.store, &first), (&other, &second)] {
            let mut task = admission();
            task.idempotency = Some(*blake3::hash(task.id.as_bytes()).as_bytes());
            let id = within_one_transaction(true, store.admit_within(transaction, task))
                .await
                .unwrap();
            admitted.push((store, id));
        }
    }
    first.commit().await.unwrap();
    second.commit().await.unwrap();
    for (store, id) in admitted {
        assert!(store.get(id).await.unwrap().is_some(), "{id} was committed");
    }
}

fn keyed(key: &str) -> TaskAdmission {
    let mut task = admission();
    task.idempotency = Some(*blake3::hash(key.as_bytes()).as_bytes());
    task
}

/// 两个调用方事务交叉接纳对方已插入、未提交的幂等键时互相等待，数据库判定死锁并回滚一方：那一方的接纳返回
/// `Unavailable`，另一方的接纳完成。提交后两个键各有一条记录，都属于完成的一方，被回滚一方的记录不存在。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL, MySQL or TiDB)"]
async fn crossed_keyed_admissions_in_two_caller_transactions_roll_one_back_as_unavailable() {
    let fixture = row_lock_fixture().await;
    let store = &fixture.store;
    let (first, second) = (connect(&fixture.url).await, connect(&fixture.url).await);
    let first = first.begin_write().await.unwrap();
    let second = second.begin_write().await.unwrap();
    let own_first = store.admit_within(&first, keyed("a")).await.unwrap();
    let own_second = store.admit_within(&second, keyed("b")).await.unwrap();
    let crossed = async {
        tokio::join!(
            store.admit_within(&first, keyed("b")),
            store.admit_within(&second, keyed("a"))
        )
    };
    let outcomes = tokio::time::timeout(EVENT_LIMIT, crossed)
        .await
        .expect("the database breaks the wait cycle within EVENT_LIMIT");
    let (survivor, victim, kept, crossed_id, lost) = match outcomes {
        (Ok(id), Err(TaskStoreError::Unavailable)) => (first, second, own_first, id, own_second),
        (Err(TaskStoreError::Unavailable), Ok(id)) => (second, first, own_second, id, own_first),
        other => panic!("exactly one crossed admission is rolled back as Unavailable: {other:?}"),
    };
    victim.rollback().await.unwrap();
    survivor.commit().await.unwrap();
    for id in [kept, crossed_id] {
        assert!(store.get(id).await.unwrap().is_some(), "{id} was committed");
    }
    assert!(
        store.get(lost).await.unwrap().is_none(),
        "{lost} was rolled back"
    );
}
