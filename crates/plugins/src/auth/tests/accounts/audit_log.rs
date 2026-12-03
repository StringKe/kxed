//! `with_audit_log()`：认证事件写进 `#[audit(history)]` 同一张 `kxed_audit_log`，按 `kind = "auth"` 区分。

use super::login::{from, wrong};
use super::{password, unique, KEY};
use crate::auth::{AuthPlugin, LoginOptions, LoginStep};
use crate::seaorm::SeaOrmPlugin;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::crypto::MIN_APP_KEY_BYTES;
use kxed_core::testing::{PluginHarness, RunningPluginHarness, STORAGE_SETTLE};
use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};

fn harness(url: &str) -> PluginHarness {
    PluginHarness::new()
        .config_override("database.url", url)
        .config_override(
            "app.key",
            STANDARD.encode(std::array::from_fn::<u8, MIN_APP_KEY_BYTES, _>(|i| {
                KEY.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8)
            })),
        )
        .config_override("auth.password.hash_memory_kib", 8)
        .config_override("auth.password.hash_iterations", 1)
        .config_override("auth.password.hash_parallelism", 1)
        .plugin(SeaOrmPlugin::new())
        .plugin(AuthPlugin::new().with_accounts().with_audit_log())
}

/// 表在启动之前由应用迁移建好，这里在同一个 SQLite 文件上先建。
pub(super) async fn audited(url: &str) -> RunningPluginHarness {
    let migrated = sea_orm::Database::connect(url).await.unwrap();
    migrated.execute_unprepared(AUDIT_LOG_TABLE).await.unwrap();
    migrated.close().await.unwrap();
    harness(url).boot().await.unwrap()
}

/// 没有建表时启动失败并说明要加的迁移，而不是之后每次登录写一条 warn。
#[tokio::test]
async fn sqlite_a_missing_audit_log_table_fails_start() {
    let path = std::env::temp_dir().join(format!("kxed-{}.sqlite", unique("no-audit-log")));
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let error = harness(&url).boot().await.err().expect("start fails");
    assert!(error.to_string().contains("history_migrations"), "{error}");
    std::fs::remove_file(path).unwrap();
}

/// SQLite 上 `audit::history_migrations()` 建出的同一张表；auth 的测试不带 seaorm 的 `migration` feature。
const AUDIT_LOG_TABLE: &str = "CREATE TABLE kxed_audit_log (id INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT, kind VARCHAR(16) NOT NULL, subject VARCHAR(64) NOT NULL, subject_id VARCHAR(255) NOT NULL, tenant_id VARCHAR(255) NOT NULL, action VARCHAR(32) NOT NULL, changes TEXT NOT NULL, actor_type VARCHAR(32) NOT NULL, actor_id VARCHAR(255) NOT NULL, created_at TEXT NOT NULL)";

/// `(subject_id, action, actor_type, actor_id)`，按写入顺序。
pub(super) async fn auth_rows(
    running: &RunningPluginHarness,
) -> Vec<(String, String, String, String)> {
    let database = running.require_state::<DatabaseConnection>().unwrap();
    let query = "SELECT subject, subject_id, action, actor_type, actor_id FROM kxed_audit_log WHERE kind = 'auth' ORDER BY id";
    let statement = Statement::from_string(database.get_database_backend(), query);
    let rows = database.query_all_raw(statement).await.unwrap();
    rows.iter()
        .map(|row| {
            assert_eq!(row.try_get::<String>("", "subject").unwrap(), "user");
            let column = |name: &str| row.try_get::<String>("", name).unwrap();
            (
                column("subject_id"),
                column("action"),
                column("actor_type"),
                column("actor_id"),
            )
        })
        .collect()
}

pub(super) async fn settled_rows(
    running: &RunningPluginHarness,
    count: usize,
) -> Vec<(String, String, String, String)> {
    tokio::time::timeout(STORAGE_SETTLE, async {
        loop {
            let rows = auth_rows(running).await;
            if rows.len() >= count {
                return rows;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the observer writes the rows")
}

#[tokio::test]
async fn sqlite_a_failed_and_a_successful_sign_in_are_one_row_each() {
    let path = std::env::temp_dir().join(format!("kxed-{}.sqlite", unique("audit-log")));
    let mut running = audited(&format!("sqlite://{}?mode=rwc", path.display())).await;
    let erin = unique("erin");
    let accounts = from(&running, "192.0.2.40");
    let principal = accounts.register(&erin, password()).await.unwrap();
    let refused = accounts.login(&erin, wrong()).await;
    assert_eq!(
        refused.err().map(|error| error.status().as_u16()),
        Some(401)
    );
    let Ok(LoginStep::Authenticated(signed_in)) = accounts.login(&erin, password()).await else {
        panic!("the right password signs in");
    };
    accounts
        .auth_sessions()
        .issue_token(signed_in, LoginOptions::default())
        .await
        .unwrap();
    let id = principal.subject;
    assert_eq!(
        settled_rows(&running, 2).await,
        [
            (
                id.clone(),
                "login_failed".into(),
                "system".into(),
                String::new()
            ),
            (id.clone(), "token_issued".into(), "user".into(), id.clone()),
        ]
    );
    running.shutdown().await.unwrap();
    std::fs::remove_file(path).unwrap();
}
