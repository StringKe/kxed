use crate::DatabaseConfig;
use kxed_core::ExposeSecret;
use sea_orm::{Database, DatabaseConnection, DbErr};
use std::time::{Duration, Instant};

const BUSY_RETRY: Duration = Duration::from_millis(20);

impl DatabaseConfig {
    /// 按本配置建连接池。多个进程同时首次把同一 SQLite 文件切到 WAL 时，锁升级直接返回 BUSY/LOCKED，
    /// 不经过 busy handler；这两类错误在 `startup_timeout` 内重试，其余错误立即返回。
    /// 返回的连接带语句耗时指标 `kxed_database_query_duration_seconds`；绕过本方法自建的池没有这项指标。
    pub async fn connect(&self) -> Result<DatabaseConnection, DbErr> {
        let deadline = Instant::now() + self.startup_timeout;
        let sqlite = self.url.expose_secret().starts_with("sqlite:");
        loop {
            match Database::connect(self.connect_options()).await {
                Err(error) if sqlite && busy(&error) && Instant::now() + BUSY_RETRY < deadline => {
                    tokio::time::sleep(BUSY_RETRY).await;
                }
                Ok(mut connection) => {
                    crate::query_metrics::install(&mut connection);
                    return Ok(connection);
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// SQLite 内存库只在本进程内：建在这个库上的存储按进程内实现判定集群拓扑。
    pub fn is_process_local(&self) -> bool {
        crate::memory::is_sqlite_memory(self.url.expose_secret())
    }
}

/// SQLite 扩展错误码的低 8 位是主码：5 是 SQLITE_BUSY，6 是 SQLITE_LOCKED。
#[cfg(feature = "sqlite")]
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

/// 未编入 SQLite driver 时 `sqlite:` URL 连不上，没有 BUSY 可重试。
#[cfg(not(feature = "sqlite"))]
fn busy(_: &DbErr) -> bool {
    false
}
