//! 调用方事务内接纳的语句数：`emit(..).within(..)` 不带 key 时派生键在库里不存在，跳过同键预读。
//! 按 `DatabaseFixture` 选到的后端运行，task-sql 轮次因此在 PostgreSQL 与 MySQL 上各核对一次。

use super::support::{admission, connect, DatabaseFixture};
use kxed_task::storage::{within_one_transaction, BeginWrite as _};
use sea_orm::DbBackend;
use std::sync::{Arc, Mutex};

const RECORDS: usize = 2;

fn is_identity_query(sql: &str) -> bool {
    ["pragma_database_list", "DATABASE()", "current_database()"]
        .iter()
        .any(|marker| sql.contains(marker))
}

/// 每条记录的语句数按 STORAGE.md「调用方事务内的接纳」：PostgreSQL 与 SQLite 1 条插入，
/// MySQL 与 TiDB 4 条（置空过期同键、删除过期同 id、插入、读回）；调用方给出幂等键时再多 1 条预读。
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
    let per_record = match backend {
        DbBackend::MySql => 4,
        _ => 1,
    };
    for (fresh_keys, preread) in [(true, 0), (false, 1)] {
        let transaction = business.begin_write().await.unwrap();
        let before = issued.lock().unwrap().len();
        within_one_transaction(fresh_keys, async {
            for _ in 0..RECORDS {
                let mut task = admission();
                task.idempotency = Some(*blake3::hash(task.id.as_bytes()).as_bytes());
                fixture.store.admit_in(&transaction, task).await.unwrap();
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
            1 + RECORDS * (per_record + preread),
            "{backend:?} fresh_keys={fresh_keys}: {statements:#?}"
        );
    }
}
