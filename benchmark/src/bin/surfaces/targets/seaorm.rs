use super::support::{config_values, payload, text, IO_LIMIT};
use crate::load::{CallFuture, Client, Outcome, StopFuture, Target};
use kxed::app::AppCtxAccess as _;
use kxed::plugins::seaorm::{DatabaseConnection, SeaOrmPlugin};
use kxed::serde_json::json;
use kxed::App;
use sea_orm::sqlx::sqlite::SqliteJournalMode;
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DbBackend, DbErr, Statement};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

const POOL_SIZE: u32 = 16;
const VALUE_BYTES: usize = 64;
// WHY: 短于 IO_LIMIT，过载时借连接超时要在外层 5s 超时前先给出可分类的 ConnectionAcquire。
const ACQUIRE_TIMEOUT_MS: u64 = 1_000;
const CREATE_SQL: &str =
    "CREATE TABLE IF NOT EXISTS kxed_surfaces_s19 (id TEXT PRIMARY KEY, value BLOB NOT NULL)";
const UPSERT_SQL: &str = "INSERT INTO kxed_surfaces_s19 (id, value) VALUES (?, ?) ON CONFLICT(id) DO UPDATE SET value = excluded.value";
const SELECT_SQL: &str = "SELECT value FROM kxed_surfaces_s19 WHERE id = ?";

/// kxed 模式经 seaorm plugin 装配出的 DatabaseConnection；sea-orm 模式用同样连接设置直接 `Database::connect`。
/// 两者是同一个 `sea_orm::DatabaseConnection` 类型，call 侧逻辑完全共用；库文件在临时目录里，随 stop 一并清理。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    let storage = tempfile::tempdir().map_err(text)?;
    let url = format!(
        "sqlite:{}?mode=rwc",
        storage.path().join("surfaces.db").display()
    );
    let (connection, teardown): (Arc<DatabaseConnection>, StopFuture) = match mode.as_str() {
        "kxed" => {
            let loader = config_values(&[
                ("database.url", json!(url)),
                ("database.max_connections", json!(POOL_SIZE)),
                ("database.min_connections", json!(POOL_SIZE)),
                (
                    "database.acquire_timeout",
                    json!(format!("{ACQUIRE_TIMEOUT_MS}ms")),
                ),
                ("database.sqlite_journal_mode", json!("wal")),
            ])?;
            let running = App::new()
                .config(loader)
                .plugin(SeaOrmPlugin::new())
                .start()
                .await
                .map_err(text)?;
            let Some(connection) = running.state::<DatabaseConnection>() else {
                let _ = running.shutdown().await;
                return Err("DatabaseConnection missing from the assembly".into());
            };
            (
                connection,
                Box::pin(async move { running.shutdown().await.map_err(text) }),
            )
        }
        "sea-orm" => {
            let mut options = ConnectOptions::new(url);
            options
                .max_connections(POOL_SIZE)
                .min_connections(POOL_SIZE)
                .acquire_timeout(Duration::from_millis(ACQUIRE_TIMEOUT_MS))
                .sqlx_logging(false)
                .test_before_acquire(false);
            options.map_sqlx_sqlite_opts(|sqlite| sqlite.journal_mode(SqliteJournalMode::Wal));
            let connection = Arc::new(Database::connect(options).await.map_err(text)?);
            let teardown_connection = connection.clone();
            (
                connection,
                Box::pin(async move { teardown_connection.close_by_ref().await.map_err(text) }),
            )
        }
        other => return Err(format!("S19 has no mode {other}")),
    };
    connection
        .execute_unprepared(CREATE_SQL)
        .await
        .map_err(text)?;
    let prefix = Uuid::new_v4();
    let counter = Arc::new(AtomicU64::new(0));
    Ok(Target::new(
        move || {
            let connection = connection.clone();
            let counter = counter.clone();
            Box::pin(async move {
                let index = counter.fetch_add(1, Ordering::Relaxed);
                Ok(Box::new(SeaOrmRoundTrip {
                    connection,
                    id: row_id(prefix, index),
                    sequence: 0,
                }) as Box<dyn Client>)
            })
        },
        Box::pin(async move {
            teardown.await?;
            drop(storage);
            Ok(())
        }),
    ))
}

fn row_id(prefix: Uuid, index: u64) -> String {
    format!("kxed:surfaces:s19:{prefix}:{index}")
}

struct SeaOrmRoundTrip {
    connection: Arc<DatabaseConnection>,
    id: String,
    sequence: u64,
}

impl Client for SeaOrmRoundTrip {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.sequence += 1;
            let bytes = payload(self.sequence, VALUE_BYTES);
            let exchange = async {
                let upsert = Statement::from_sql_and_values(
                    DbBackend::Sqlite,
                    UPSERT_SQL,
                    [self.id.clone().into(), bytes.clone().into()],
                );
                self.connection.execute_raw(upsert).await?;
                let select = Statement::from_sql_and_values(
                    DbBackend::Sqlite,
                    SELECT_SQL,
                    [self.id.clone().into()],
                );
                self.connection.query_one_raw(select).await
            };
            let outcome = tokio::time::timeout(IO_LIMIT, exchange)
                .await
                .map_err(|_| "seaorm insert/select timed out".to_string())?;
            match outcome {
                Ok(Some(row)) => {
                    let read: Vec<u8> = row.try_get("", "value").map_err(text)?;
                    if read == bytes {
                        Ok(Outcome::Accepted)
                    } else {
                        Err(format!("SELECT returned a different value for {}", self.id))
                    }
                }
                Ok(None) => Err(format!("SELECT returned no row for {}", self.id)),
                Err(DbErr::ConnectionAcquire(_)) => Ok(Outcome::Rejected),
                Err(error) => Err(format!("insert/select {}: {error}", self.id)),
            }
        })
    }
}
