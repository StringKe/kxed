//! 收件人 id 列宽为 `VARCHAR(255)` 的库：接近上限的 subject 加上 guard 前缀后写不下，当批改写失败报错；加宽迁移执行后再跑，全部记录规整成功。

use crate::recipients::bare_user_for;
use crate::support::{manual, FakePush};
use kxed_core::GuardName;
use kxed_plugins::notify::{
    AppCtxNotify, NotifyStore, Recipient, DEAD_LETTER_TABLE, NOTIFICATIONS_TABLE, OUTBOX_TABLE,
};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use kxed_plugins::seaorm::{SeaOrmMigrations, SqlDialect};

const TABLES: [&str; 3] = [NOTIFICATIONS_TABLE, OUTBOX_TABLE, DEAD_LETTER_TABLE];

fn narrow(dialect: SqlDialect, table: &str) -> String {
    match dialect {
        SqlDialect::Postgres => {
            format!("ALTER TABLE {table} ALTER COLUMN recipient_id TYPE VARCHAR(255)")
        }
        _ => format!("ALTER TABLE {table} MODIFY recipient_id VARCHAR(255) NOT NULL"),
    }
}

/// 只在 PostgreSQL、MySQL 与 TiDB 上有意义：SQLite 不检查 `VARCHAR` 长度。
pub(crate) async fn narrow_column_update_on(url: &str) {
    let mut running = manual(url, &FakePush::new()).await;
    let migrations = running.require_state::<SeaOrmMigrations>().unwrap();
    let all = migrations.status().await.unwrap().len();
    migrations.reset().await.unwrap();
    // 仅执行首条建表迁移并收窄列宽为 VARCHAR(255)，后续再执行加宽迁移。
    assert_eq!(migrations.up(Some(1)).await.unwrap().len(), 1);
    let store = running.require_state::<NotifyStore>().unwrap();
    let db = running.require_state::<DatabaseConnection>().unwrap();
    let dialect = kxed_plugins::seaorm::dialect(&*db).await.unwrap();
    let subject = "s".repeat(253);
    for table in TABLES {
        db.execute_unprepared(&narrow(dialect, table))
            .await
            .unwrap();
        bare_user_for(&db, table, 9, &subject).await;
    }
    let guard = GuardName::new("user").unwrap();
    let blocked = store.update_legacy_recipients(&guard, 10).await;
    assert_eq!(
        blocked.updated, 0,
        "no row is rewritten while the column is narrow"
    );
    assert!(
        blocked.interrupted.is_some(),
        "the 258-byte recipient id does not fit VARCHAR(255)"
    );
    assert_eq!(migrations.up(None).await.unwrap().len(), all - 1);
    drop((store, db));
    running.shutdown().await.unwrap();
    // 命令运行在独立新进程中，PostgreSQL 使用当前列宽生成语句计划。
    let mut running = manual(url, &FakePush::new()).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let done = store.update_legacy_recipients(&guard, 10).await;
    assert_eq!(
        (done.updated, done.more, done.interrupted),
        (3, false, None)
    );
    let to = Recipient::user_of(&guard, &subject);
    assert_eq!(
        running
            .app()
            .notifications(&to)
            .unread_count()
            .await
            .unwrap(),
        1
    );
    drop(store);
    running.shutdown().await.unwrap();
}
