use std::collections::HashSet;
use std::fmt;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement,
    TransactionTrait,
};
use tokio::sync::{mpsc, oneshot};

use super::DiskSpoolRecord;

/// 磁盘 Spool 批量追加的错误分类：区分已确认回滚（未执行）与结果不明（不可非幂等重试）。
#[derive(Debug)]
pub(super) enum SpoolAppendError {
    RolledBack(String),
    Indeterminate(String),
}

impl fmt::Display for SpoolAppendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RolledBack(message) | Self::Indeterminate(message) => f.write_str(message),
        }
    }
}

enum SqliteCommand {
    Append {
        payloads: Vec<String>,
        reply: oneshot::Sender<Result<Vec<u64>, SpoolAppendError>>,
    },
    Peek {
        max_items: usize,
        max_bytes: usize,
        excluded: HashSet<u64>,
        reply: oneshot::Sender<Result<Vec<DiskSpoolRecord>, String>>,
    },
    Settle {
        seqs: Vec<u64>,
        reply: oneshot::Sender<Result<(), String>>,
    },
    Pending {
        reply: oneshot::Sender<Result<(u64, u64), String>>,
    },
    Prune {
        reply: oneshot::Sender<Result<u64, String>>,
    },
}

/// 基于 SQLite WAL 模式的专用单写协程磁盘 Spool，供无中心库配额的边缘节点本地落盘与按序补投。
#[derive(Clone)]
pub struct SqliteDiskSpool {
    tx: mpsc::Sender<SqliteCommand>,
}

impl SqliteDiskSpool {
    pub async fn open(dir: &Path, file_name: &str) -> Result<Self, String> {
        tokio::fs::create_dir_all(dir)
            .await
            .map_err(|error| format!("create sqlite spool dir `{}`: {error}", dir.display()))?;
        let db_path = dir.join(file_name);
        let url = format!("sqlite://{}?mode=rwc", db_path.display());
        let mut opt = ConnectOptions::new(url);
        opt.max_connections(1).min_connections(1);
        let db = Database::connect(opt)
            .await
            .map_err(|error| format!("open sqlite spool `{}`: {error}", db_path.display()))?;
        init_schema(&db).await?;

        let (tx, rx) = mpsc::channel(2_048);
        tokio::spawn(run_worker(db, rx));
        Ok(Self { tx })
    }

    pub async fn append_batch(&self, payloads: Vec<String>) -> Result<Vec<u64>, String> {
        self.append_batch_checked(payloads)
            .await
            .map_err(|error| error.to_string())
    }

    pub(super) async fn append_batch_checked(
        &self,
        payloads: Vec<String>,
    ) -> Result<Vec<u64>, SpoolAppendError> {
        let (reply, wait) = oneshot::channel();
        self.tx
            .send(SqliteCommand::Append { payloads, reply })
            .await
            .map_err(|_| SpoolAppendError::RolledBack("sqlite spool worker exited".to_owned()))?;
        wait.await.map_err(|_| {
            SpoolAppendError::Indeterminate("sqlite spool worker dropped reply".to_owned())
        })?
    }

    pub async fn peek_batch(
        &self,
        max_items: usize,
        max_bytes: usize,
    ) -> Result<Vec<DiskSpoolRecord>, String> {
        self.peek_batch_excluding(max_items, max_bytes, HashSet::new())
            .await
    }

    pub(super) async fn peek_batch_excluding(
        &self,
        max_items: usize,
        max_bytes: usize,
        excluded: HashSet<u64>,
    ) -> Result<Vec<DiskSpoolRecord>, String> {
        let (reply, wait) = oneshot::channel();
        self.tx
            .send(SqliteCommand::Peek {
                max_items,
                max_bytes,
                excluded,
                reply,
            })
            .await
            .map_err(|_| "sqlite spool worker exited".to_owned())?;
        wait.await
            .map_err(|_| "sqlite spool worker dropped reply".to_owned())?
    }

    pub async fn settle(&self, seqs: &[u64]) -> Result<(), String> {
        if seqs.is_empty() {
            return Ok(());
        }
        let (reply, wait) = oneshot::channel();
        self.tx
            .send(SqliteCommand::Settle {
                seqs: seqs.to_vec(),
                reply,
            })
            .await
            .map_err(|_| "sqlite spool worker exited".to_owned())?;
        wait.await
            .map_err(|_| "sqlite spool worker dropped reply".to_owned())?
    }

    pub async fn pending_stats(&self) -> Result<(u64, u64), String> {
        let (reply, wait) = oneshot::channel();
        self.tx
            .send(SqliteCommand::Pending { reply })
            .await
            .map_err(|_| "sqlite spool worker exited".to_owned())?;
        wait.await
            .map_err(|_| "sqlite spool worker dropped reply".to_owned())?
    }

    /// 清理已送达的历史行，控制边缘节点本地数据库体积。
    pub async fn prune_delivered(&self) -> Result<u64, String> {
        let (reply, wait) = oneshot::channel();
        self.tx
            .send(SqliteCommand::Prune { reply })
            .await
            .map_err(|_| "sqlite spool worker exited".to_owned())?;
        wait.await
            .map_err(|_| "sqlite spool worker dropped reply".to_owned())?
    }
}

async fn init_schema(db: &DatabaseConnection) -> Result<(), String> {
    for sql in [
        "PRAGMA journal_mode = WAL",
        "PRAGMA synchronous = NORMAL",
        "CREATE TABLE IF NOT EXISTS kxed_batch_spool (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            payload TEXT NOT NULL,
            payload_bytes INTEGER NOT NULL,
            created_at_ms INTEGER NOT NULL,
            delivered_at_ms INTEGER
        )",
        "CREATE INDEX IF NOT EXISTS idx_kxed_batch_spool_pending ON kxed_batch_spool (delivered_at_ms, seq)",
    ] {
        db.execute_raw(Statement::from_string(DbBackend::Sqlite, sql))
            .await
            .map_err(|error| format!("sqlite spool init failed: {error}"))?;
    }
    Ok(())
}

async fn run_worker(db: DatabaseConnection, mut rx: mpsc::Receiver<SqliteCommand>) {
    while let Some(command) = rx.recv().await {
        match command {
            SqliteCommand::Append { payloads, reply } => {
                let _ = reply.send(exec_append(&db, payloads).await);
            }
            SqliteCommand::Peek {
                max_items,
                max_bytes,
                excluded,
                reply,
            } => {
                let _ = reply.send(exec_peek(&db, max_items, max_bytes, &excluded).await);
            }
            SqliteCommand::Settle { seqs, reply } => {
                let _ = reply.send(exec_settle(&db, &seqs).await);
            }
            SqliteCommand::Pending { reply } => {
                let _ = reply.send(exec_pending(&db).await);
            }
            SqliteCommand::Prune { reply } => {
                let _ = reply.send(exec_prune(&db).await);
            }
        }
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

async fn exec_append(
    db: &DatabaseConnection,
    payloads: Vec<String>,
) -> Result<Vec<u64>, SpoolAppendError> {
    if payloads.is_empty() {
        return Ok(Vec::new());
    }
    let tx = db
        .begin()
        .await
        .map_err(|error| SpoolAppendError::RolledBack(format!("sqlite spool begin: {error}")))?;
    let created = now_ms();
    let mut seqs = Vec::with_capacity(payloads.len());
    for payload in payloads {
        let bytes = i64::try_from(payload.len()).unwrap_or(i64::MAX);
        let stmt = Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "INSERT INTO kxed_batch_spool (payload, payload_bytes, created_at_ms) VALUES (?, ?, ?)",
            [payload.into(), bytes.into(), created.into()],
        );
        match tx.execute_raw(stmt).await {
            Ok(res) => seqs.push(res.last_insert_id()),
            Err(error) => {
                return match tx.rollback().await {
                    Ok(()) => Err(SpoolAppendError::RolledBack(format!(
                        "sqlite spool insert: {error}"
                    ))),
                    Err(rollback_err) => Err(SpoolAppendError::Indeterminate(format!(
                        "sqlite spool insert failed ({error}) and rollback failed ({rollback_err})"
                    ))),
                };
            }
        }
    }
    tx.commit().await.map_err(|error| {
        SpoolAppendError::Indeterminate(format!("sqlite spool commit: {error}"))
    })?;
    Ok(seqs)
}

async fn exec_peek(
    db: &DatabaseConnection,
    max_items: usize,
    max_bytes: usize,
    excluded: &HashSet<u64>,
) -> Result<Vec<DiskSpoolRecord>, String> {
    let fetch_limit = max_items.max(1).saturating_add(excluded.len());
    let limit = i64::try_from(fetch_limit).unwrap_or(i64::MAX);
    let stmt = Statement::from_sql_and_values(
        DbBackend::Sqlite,
        "SELECT seq, payload, payload_bytes FROM kxed_batch_spool WHERE delivered_at_ms IS NULL ORDER BY seq ASC LIMIT ?",
        [limit.into()],
    );
    let rows = db
        .query_all_raw(stmt)
        .await
        .map_err(|error| format!("sqlite spool query: {error}"))?;
    let mut records = Vec::with_capacity(rows.len().min(max_items.max(1)));
    let mut total_bytes = 0_usize;
    for row in rows {
        let seq: i64 = row
            .try_get("", "seq")
            .map_err(|error| format!("sqlite spool seq: {error}"))?;
        let seq_u64 = u64::try_from(seq).unwrap_or(0);
        if excluded.contains(&seq_u64) {
            continue;
        }
        if records.len() >= max_items.max(1) {
            break;
        }
        let payload: String = row
            .try_get("", "payload")
            .map_err(|error| format!("sqlite spool payload: {error}"))?;
        let len: i64 = row
            .try_get("", "payload_bytes")
            .map_err(|error| format!("sqlite spool bytes: {error}"))?;
        let len = usize::try_from(len).unwrap_or(payload.len());
        if !records.is_empty() && total_bytes.saturating_add(len) > max_bytes {
            break;
        }
        total_bytes = total_bytes.saturating_add(len);
        records.push(DiskSpoolRecord {
            seq: seq_u64,
            payload,
            payload_bytes: len,
        });
    }
    Ok(records)
}

async fn exec_settle(db: &DatabaseConnection, seqs: &[u64]) -> Result<(), String> {
    let delivered = now_ms();
    for &seq in seqs {
        let stmt = Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "UPDATE kxed_batch_spool SET delivered_at_ms = ? WHERE seq = ? AND delivered_at_ms IS NULL",
            [delivered.into(), (seq as i64).into()],
        );
        db.execute_raw(stmt)
            .await
            .map_err(|error| format!("sqlite spool settle: {error}"))?;
    }
    Ok(())
}

async fn exec_pending(db: &DatabaseConnection) -> Result<(u64, u64), String> {
    let stmt = Statement::from_string(
        DbBackend::Sqlite,
        "SELECT COUNT(*) AS cnt, COALESCE(SUM(payload_bytes), 0) AS bytes FROM kxed_batch_spool WHERE delivered_at_ms IS NULL",
    );
    let Some(row) = db
        .query_one_raw(stmt)
        .await
        .map_err(|error| format!("sqlite spool pending: {error}"))?
    else {
        return Ok((0, 0));
    };
    let cnt = u64::try_from(row.try_get::<i64>("", "cnt").unwrap_or(0)).unwrap_or(0);
    let bytes = u64::try_from(row.try_get::<i64>("", "bytes").unwrap_or(0)).unwrap_or(0);
    Ok((cnt, bytes))
}

async fn exec_prune(db: &DatabaseConnection) -> Result<u64, String> {
    let stmt = Statement::from_string(
        DbBackend::Sqlite,
        "DELETE FROM kxed_batch_spool WHERE delivered_at_ms IS NOT NULL",
    );
    let res = db
        .execute_raw(stmt)
        .await
        .map_err(|error| format!("sqlite spool prune: {error}"))?;
    Ok(res.rows_affected())
}
