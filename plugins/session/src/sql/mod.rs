use crate::{LoadedRecord, SessionBackend, SessionKey, StoredRecord};
use sea_orm::sea_query::{Expr, ExprTrait, Func, OnConflict, Query};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseConnectionType, DbBackend, DbErr, Statement,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
use time::OffsetDateTime;
use tower_sessions::session_store::{self, Error};

mod lease;
mod schema;

const TABLE: &str = "kxed_session_records";
/// 每次 create 顺带删掉的过期行上限：不需要单独的清理任务，也不会一次锁住整张表。
const EXPIRED_SWEEP_BATCH: u64 = 64;

/// 把 session record 存进应用的 SQL 数据库（SQLite、PostgreSQL、MySQL），多个进程共用同一张表。
/// 表由 [`SqlSessionStore::migrate`] 建立；到期按应用时钟判定，过期行在之后的 create 中分批删除。
#[derive(Clone)]
pub struct SqlSessionStore {
    database: DatabaseConnection,
    process_local: bool,
}

impl std::fmt::Debug for SqlSessionStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SqlSessionStore")
            .field("backend", &self.database.get_database_backend())
            .field("process_local", &self.process_local)
            .finish()
    }
}

impl SqlSessionStore {
    /// SQLite 连接会查询一次 `main` 库的文件名：内存库只在本进程内，N>1 下按进程内 store 处理。
    pub async fn new(database: DatabaseConnection) -> session_store::Result<Self> {
        if matches!(database.inner, DatabaseConnectionType::Disconnected) {
            return Err(Error::Backend(
                "session store needs a connected database".to_owned(),
            ));
        }
        let process_local = match database.get_database_backend() {
            DbBackend::Sqlite => in_memory(&database).await?,
            _ => false,
        };
        Ok(Self {
            database,
            process_local,
        })
    }

    /// 建表与 `expires_at` 索引，可重复执行；PostgreSQL 上多个进程同时迁移由 advisory lock 串行。
    pub async fn migrate(database: &DatabaseConnection) -> session_store::Result<()> {
        schema::migrate(database).await
    }

    /// 内存 SQLite 为 true。
    pub fn is_process_local(&self) -> bool {
        self.process_local
    }

    fn backend(&self) -> DbBackend {
        self.database.get_database_backend()
    }

    /// 过期的 record 与租约各删一批；租约行只在持有者没来得及释放时留下。
    async fn sweep(&self) -> session_store::Result<()> {
        self.sweep_table(TABLE, "expires_at", now()).await?;
        self.sweep_table(lease::LEASE_TABLE, "expires_unix_ms", lease::now_unix_ms())
            .await
    }

    async fn sweep_table(&self, table: &str, column: &str, now: i64) -> session_store::Result<()> {
        let expired = Expr::col(column.to_owned()).lte(now);
        let mut delete = Query::delete();
        delete.from_table(table.to_owned());
        if self.backend() == DbBackend::MySql {
            // MySQL 不支持在 IN 子查询里用 LIMIT，也不能在 DELETE 里读同一张表；它直接支持 DELETE ... LIMIT。
            delete.and_where(expired).limit(EXPIRED_SWEEP_BATCH);
        } else {
            let batch = Query::select()
                .column("id")
                .from(table.to_owned())
                .and_where(expired)
                .limit(EXPIRED_SWEEP_BATCH)
                .to_owned();
            delete.and_where(Expr::col("id").in_subquery(batch));
        }
        self.database.execute(&delete).await.map_err(unavailable)?;
        Ok(())
    }
}

/// 内存库没有主库文件；URL 写法有 `:memory:`、`mode=memory` 等多种，不按字符串判断。
async fn in_memory(database: &DatabaseConnection) -> session_store::Result<bool> {
    let identity = kxed_core::database::database_identity(database)
        .await
        .map_err(unavailable)?;
    Ok(identity.is_none())
}

fn now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

/// 驱动错误文本会带出 SQL 与连接地址；返回固定文本，调用方的失败日志只写类别。
fn unavailable(error: DbErr) -> Error {
    let kind = match error {
        DbErr::ConnectionAcquire(_) => "pool",
        DbErr::Conn(_) => "connection",
        DbErr::Exec(_) | DbErr::Query(_) => "statement",
        _ => "other",
    };
    tracing::debug!(kind, "session store query failed");
    Error::Backend("session store unavailable".to_owned())
}

/// 持续失败（例如没有 DELETE 权限）时每次 create 都走到这里，日志按进程每 10 秒至多一条，`suppressed` 是其间省略的次数。
fn sweep_failed() {
    static ANCHOR: OnceLock<Instant> = OnceLock::new();
    static NEXT_LOG: AtomicU64 = AtomicU64::new(0);
    static SUPPRESSED: AtomicU64 = AtomicU64::new(0);
    static TURN: Mutex<()> = Mutex::new(());
    crate::metrics::count_sweep_failure();
    let now = ANCHOR.get_or_init(Instant::now).elapsed().as_secs();
    let due = || now >= NEXT_LOG.load(Ordering::Acquire);
    if due() {
        let _turn = TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if due() {
            let suppressed = SUPPRESSED.swap(0, Ordering::AcqRel);
            NEXT_LOG.store(now + 10, Ordering::Release);
            tracing::warn!(
                suppressed,
                "expired session sweep failed; the new session is still written"
            );
            return;
        }
    }
    SUPPRESSED.fetch_add(1, Ordering::AcqRel);
}

/// `id` 列存 [`SessionKey`] 的十六进制摘要，表里没有 cookie 原值。
impl SessionBackend for SqlSessionStore {
    async fn create(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<bool> {
        // 清理只是顺带的维护，锁等待或语句失败不能让登录与新访客跟着失败。
        if self.sweep().await.is_err() {
            sweep_failed();
        }
        let values = [
            key.to_string().into(),
            record.bytes.clone().into(),
            record.expiry.unix_timestamp().into(),
        ];
        let result = if self.backend() == DbBackend::MySql {
            let statement = Statement::from_sql_and_values(
                DbBackend::MySql,
                "INSERT IGNORE INTO kxed_session_records (id, bytes, expires_at) VALUES (?, ?, ?)",
                values,
            );
            self.database.execute_raw(statement).await
        } else {
            let insert = Query::insert()
                .into_table(TABLE)
                .columns(["id", "bytes", "expires_at"])
                .values_panic(values.map(Expr::val))
                .on_conflict(OnConflict::column("id").do_nothing().to_owned())
                .to_owned();
            self.database.execute(&insert).await
        };
        Ok(result.map_err(unavailable)?.rows_affected() == 1)
    }

    /// 只改写仍未过期的行：logout 删除或过期后，并发请求晚到的保存不能恢复 session。
    async fn save(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<()> {
        let update = Query::update()
            .table(TABLE)
            .value("bytes", record.bytes.clone())
            .value("expires_at", record.expiry.unix_timestamp())
            .and_where(Expr::col("id").eq(key.to_string()))
            .and_where(Expr::col("expires_at").gt(now()))
            .to_owned();
        self.database.execute(&update).await.map_err(unavailable)?;
        Ok(())
    }

    /// 超限 record 只按字节长度判定，内容不出数据库。
    async fn load(&self, key: SessionKey, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        let length = match self.backend() {
            DbBackend::Postgres => "octet_length",
            _ => "length",
        };
        let max_bytes = i64::try_from(max_bytes).unwrap_or(i64::MAX);
        let bounded = Expr::case(
            Func::cust(length).arg(Expr::col("bytes")).lte(max_bytes),
            Expr::col("bytes"),
        )
        .finally(Expr::null());
        let select = Query::select()
            .expr_as(bounded, "bytes")
            .from(TABLE)
            .and_where(Expr::col("id").eq(key.to_string()))
            .and_where(Expr::col("expires_at").gt(now()))
            .to_owned();
        let Some(row) = self
            .database
            .query_one(&select)
            .await
            .map_err(unavailable)?
        else {
            return Ok(LoadedRecord::Missing);
        };
        Ok(
            match row
                .try_get::<Option<Vec<u8>>>("", "bytes")
                .map_err(unavailable)?
            {
                None => LoadedRecord::Oversized,
                Some(bytes) => LoadedRecord::Encoded(bytes),
            },
        )
    }

    async fn delete(&self, key: SessionKey) -> session_store::Result<()> {
        let delete = Query::delete()
            .from_table(TABLE)
            .and_where(Expr::col("id").eq(key.to_string()))
            .to_owned();
        self.database.execute(&delete).await.map_err(unavailable)?;
        Ok(())
    }

    /// 一条 `COUNT(*)`，按 `expires_at` 过滤，走它的索引范围扫描。
    async fn count(&self) -> session_store::Result<Option<u64>> {
        let select = Query::select()
            .expr_as(Func::count(Expr::col("id")), "live")
            .from(TABLE)
            .and_where(Expr::col("expires_at").gt(now()))
            .to_owned();
        let row = self
            .database
            .query_one(&select)
            .await
            .map_err(unavailable)?;
        let live = match row {
            Some(row) => row.try_get::<i64>("", "live").map_err(unavailable)?,
            None => 0,
        };
        Ok(Some(u64::try_from(live).unwrap_or_default()))
    }

    fn supports_lease(&self) -> bool {
        true
    }

    /// 租约在 `kxed_session_leases` 表，`migrate` 与 record 表一起建。
    async fn try_lease(
        &self,
        key: SessionKey,
        owner: u128,
        lease_duration: std::time::Duration,
    ) -> session_store::Result<bool> {
        self.insert_lease(key, owner, lease_duration).await
    }

    async fn release_lease(&self, key: SessionKey, owner: u128) -> session_store::Result<()> {
        self.delete_lease(key, owner).await
    }
}
