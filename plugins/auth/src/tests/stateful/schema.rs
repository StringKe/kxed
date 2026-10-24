//! 已有库的认证表还是改名前的列时，启动失败并点名表与列，而不是建表空转、之后每次登录 503。

use crate::{AuthError, AuthStore, SqlAuthStore, UnavailableCause};
use kxed_plugin_seaorm::SeaOrmPlugin;
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection};

/// `idle_secs` 改名前建出的 `kxed_auth_records`，审计列与现版本相同。
pub(super) const OLD_RECORDS: &str = "CREATE TABLE kxed_auth_records (
    namespace VARCHAR(64) NOT NULL, id VARCHAR(32) NOT NULL, account VARCHAR(64) NOT NULL,
    device VARCHAR(128) NOT NULL, expires_at BIGINT NOT NULL, idle_seconds BIGINT NOT NULL,
    last_seen_at BIGINT NOT NULL, cookie_id VARCHAR(256) NULL, body TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT '', created_by_id VARCHAR(64) NOT NULL DEFAULT '',
    created_by_type VARCHAR(32) NOT NULL DEFAULT '', updated_at TEXT NOT NULL DEFAULT '',
    updated_by_id VARCHAR(64) NOT NULL DEFAULT '', updated_by_type VARCHAR(32) NOT NULL DEFAULT '',
    deleted_at TEXT NULL, deleted_by_id VARCHAR(64) NULL, deleted_by_type VARCHAR(32) NULL,
    PRIMARY KEY (namespace, id)
)";

/// 单连接：`sqlite::memory:` 的每条连接是各自的库。
pub(super) async fn memory() -> DatabaseConnection {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).sqlx_logging(false);
    Database::connect(options).await.unwrap()
}

#[tokio::test]
async fn sqlite_schema_with_an_old_column_name_fails_migrate() {
    let database = memory().await;
    database.execute_unprepared(OLD_RECORDS).await.unwrap();
    let before = UnavailableCause::StoreCorrupt.unavailable_total();
    let migrated = SqlAuthStore::migrate(&database, super::TEXT_IDS).await;
    assert_eq!(migrated, Err(AuthError::Unavailable));
    assert!(UnavailableCause::StoreCorrupt.unavailable_total() > before);
}

#[tokio::test]
async fn sqlite_schema_with_an_old_column_name_fails_start() {
    let path = std::env::temp_dir().join(format!(
        "kxed-auth-schema-{}-{}.sqlite",
        std::process::id(),
        line!()
    ));
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let database = Database::connect(&url).await.unwrap();
    database.execute_unprepared(OLD_RECORDS).await.unwrap();
    database.close().await.unwrap();
    let error = super::harness()
        .config_override("database.url", &url)
        .plugin(SeaOrmPlugin::new())
        .plugin(crate::AuthPlugin::new().with_database(super::accepting()))
        .boot()
        .await
        .err()
        .expect("start fails on the old table")
        .to_string();
    for name in ["kxed_auth_records", "idle_seconds", "idle_secs"] {
        assert!(error.contains(name), "{error}");
    }
    std::fs::remove_file(path).unwrap();
}

/// 新库建表后结构完整，再次迁移不报不符，空库读取得到 None。
#[tokio::test]
async fn sqlite_schema_created_by_migrate_matches() {
    let database = memory().await;
    for _ in 0..2 {
        SqlAuthStore::migrate(&database, super::TEXT_IDS)
            .await
            .unwrap();
    }
    let store = SqlAuthStore::new(database, "schema").await.unwrap();
    assert!(matches!(store.load("missing", 1, false).await, Ok(None)));
}
