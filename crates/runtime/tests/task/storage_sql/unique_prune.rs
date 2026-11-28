//! 唯一键行对 `TaskStore` 读接口不可见，清理只能从控制表的行数观察；Redis 的唯一键不走这张表，所以不放进共用的 storage_contract。

use super::support::{admission, DatabaseFixture};
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{TaskAdmission, TaskStore, UniqueKey, UniquePolicy};
use kxed_runtime::task::{TaskId, TaskStatus};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::ConnectionTrait;
use std::time::Duration;

const PAGE: usize = 3;
const RETENTION: Duration = Duration::from_secs(60);

fn unique(key: u8) -> TaskAdmission {
    TaskAdmission {
        unique: Some(UniqueKey {
            digest: [key; 32],
            policy: UniquePolicy::UntilFinished,
            period: None,
            replace: None,
        }),
        ..admission()
    }
}

/// 本命名空间唯一键行的持有者，按键排序。
async fn holders(fixture: &DatabaseFixture) -> Vec<String> {
    let query = Query::select()
        .column("payload")
        .from("kxed_task_control")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("kind").eq(5_i64))
        .order_by("name", sea_orm::sea_query::Order::Asc)
        .to_owned();
    let rows = fixture.database.query_all(&query).await.unwrap();
    rows.into_iter()
        .map(|row| row.try_get::<String>("", "payload").unwrap())
        .collect()
}

/// 持有者已结束的唯一键行；取消后记录仍在保留期内，`prune` 不删记录，只翻唯一键页。
async fn stale(fixture: &DatabaseFixture, key: u8) {
    let task = unique(key);
    assert_eq!(fixture.store.admit(task.clone()).await.unwrap(), task.id);
    let cancel = fixture
        .store
        .cancel(task.id, "cancelled".into(), RETENTION, Actor::system());
    cancel.await.unwrap();
    let record = fixture.store.get(task.id).await.unwrap().unwrap();
    assert_eq!(record.status, TaskStatus::Cancelled);
}

async fn prune(fixture: &DatabaseFixture) {
    assert_eq!(fixture.store.prune(PAGE, RETENTION).await.unwrap(), 0);
}

/// 失效行多于一页：每轮至多删一页，翻到末尾后从头再来，最终只剩仍挡着提交的持有者。
#[tokio::test]
async fn unique_rows_of_finished_holders_are_pruned_one_page_per_round() {
    let fixture = DatabaseFixture::new().await;
    for key in 1..=7 {
        stale(&fixture, key).await;
    }
    let live = unique(200);
    assert_eq!(fixture.store.admit(live.clone()).await.unwrap(), live.id);
    assert_eq!(holders(&fixture).await.len(), 8);
    for remaining in [5, 2, 1] {
        prune(&fixture).await;
        assert_eq!(holders(&fixture).await.len(), remaining);
    }
    stale(&fixture, 0).await;
    prune(&fixture).await;
    assert_eq!(holders(&fixture).await, [live.id.to_string()]);
    let duplicate = unique(200);
    let admitted: TaskId = fixture.store.admit(duplicate).await.unwrap();
    assert_eq!(admitted, live.id);
}
