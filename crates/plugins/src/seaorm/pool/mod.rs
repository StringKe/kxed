pub(crate) mod dialect;
pub(crate) mod health;
pub(crate) mod identity;
pub(crate) mod memory;
pub(crate) mod mysql_release;
pub(crate) mod quarantine;
pub(crate) mod query_metrics;
pub(crate) mod relative;
pub(crate) mod release;
pub(crate) mod supplied;
#[cfg(feature = "seaorm-mysql")]
pub(crate) mod tidb_preset;

#[cfg(all(test, feature = "seaorm-mysql"))]
mod fake_mysql_server;
#[cfg(all(test, feature = "seaorm-mysql"))]
mod mysql_release_tests;
#[cfg(all(test, feature = "seaorm-sqlite"))]
mod query_metrics_tests;
#[cfg(all(test, feature = "seaorm-sqlite"))]
mod release_tests;
#[cfg(all(test, feature = "seaorm-mysql"))]
mod tests;

use crate::seaorm::DatabaseConfig;
use kxed_core::ExposeSecret;
use sea_orm::{Database, DatabaseConnection, DbErr};
use std::time::{Duration, Instant};

const BUSY_RETRY: Duration = Duration::from_millis(20);

impl DatabaseConfig {
    /// 按配置建立连接池并挂载 `kxed_database_query_duration_seconds` 耗时指标；多进程并发首次切换 SQLite WAL 触发的 BUSY/LOCKED 在 `startup_timeout` 内自动重试。
    pub async fn connect(&self) -> Result<DatabaseConnection, DbErr> {
        let deadline = Instant::now() + self.startup_timeout;
        let sqlite = self.url.expose_secret().starts_with("sqlite:");
        loop {
            let (options, dialect) = self.connect_options_with_dialect();
            match Database::connect(options).await {
                Err(error) if sqlite && busy(&error) && Instant::now() + BUSY_RETRY < deadline => {
                    tokio::time::sleep(BUSY_RETRY).await;
                }
                Ok(mut connection) => {
                    dialect.bind(&connection);
                    self::query_metrics::install(&mut connection);
                    return Ok(connection);
                }
                Err(error) => return Err(dialect.enrich_connect_error(error)),
            }
        }
    }

    /// 探测 `url` 是否指向进程内 SQLite 内存库（区分共享、进程内与无法确认）。
    pub fn locality(&self) -> memory::ConnectionLocality {
        self::memory::sqlite_url_locality(self.url.expose_secret())
    }

    /// 判断 `url` 在多进程下是否应被视为进程内 SQLite 内存库（fail-closed）。
    pub fn is_process_local(&self) -> bool {
        self.locality().blocks_multi_process()
    }
}

/// SQLite 扩展错误码低 8 位主码：5 为 SQLITE_BUSY，6 为 SQLITE_LOCKED。
#[cfg(feature = "seaorm-sqlite")]
fn busy(error: &DbErr) -> bool {
    let DbErr::Conn(sea_orm::RuntimeErr::SqlxError(error)) = error else {
        return false;
    };
    error
        .as_database_error()
        .and_then(|error| error.code())
        .and_then(|code| code.parse::<u32>().ok())
        .is_some_and(|code| matches!(code & 0xff, 5 | 6))
}

#[cfg(not(feature = "seaorm-sqlite"))]
fn busy(_: &DbErr) -> bool {
    false
}
