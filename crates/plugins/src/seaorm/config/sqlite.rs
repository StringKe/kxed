use serde::Deserialize;

/// 默认的 rollback journal 下，一个停在读事务里的进程会让共用同一文件的其他进程写入持续 BUSY；多进程共用文件库时选 `wal`。不设置时沿用 SQLite 默认与文件已有的模式。
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SqliteJournalMode {
    Delete,
    Truncate,
    Persist,
    Memory,
    Wal,
    Off,
}

/// 等写锁与等池连接同一上限，与 Task 存储自建池按 `tasks.storage.connect_timeout` 设置 `busy_timeout` 一致。
#[cfg(feature = "seaorm-sqlite")]
pub(super) fn apply(
    options: &mut sea_orm::ConnectOptions,
    mode: Option<SqliteJournalMode>,
    busy_timeout: std::time::Duration,
) {
    options.map_sqlx_sqlite_opts(move |sqlite| match mode {
        Some(mode) => sqlite.busy_timeout(busy_timeout).journal_mode(mode.into()),
        None => sqlite.busy_timeout(busy_timeout),
    });
}

#[cfg(feature = "seaorm-sqlite")]
impl From<SqliteJournalMode> for sea_orm::sqlx::sqlite::SqliteJournalMode {
    fn from(mode: SqliteJournalMode) -> Self {
        match mode {
            SqliteJournalMode::Delete => Self::Delete,
            SqliteJournalMode::Truncate => Self::Truncate,
            SqliteJournalMode::Persist => Self::Persist,
            SqliteJournalMode::Memory => Self::Memory,
            SqliteJournalMode::Wal => Self::Wal,
            SqliteJournalMode::Off => Self::Off,
        }
    }
}
