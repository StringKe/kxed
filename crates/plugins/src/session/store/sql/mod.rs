#[cfg(not(kxed_loom))]
use crate::session::layer::announce::Announce;
use crate::session::{LoadedRecord, SessionBackend, SessionKey, SessionTables, StoredRecord};
use kxed_core::database::TableNameError;
use sea_orm::sea_query::{Expr, ExprTrait, Func, OnConflict, Query};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseConnectionType, DbBackend, DbErr, Statement,
};
use sha2::{Digest, Sha256};
use std::sync::Arc;
#[cfg(not(kxed_loom))]
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(not(kxed_loom))]
use std::time::Instant;
use time::OffsetDateTime;
use tower_sessions_core::session_store::{self, Error};

mod lease;
#[cfg(feature = "seaorm-migration")]
mod migration;
mod schema;

#[cfg(feature = "seaorm-migration")]
pub use migration::{session_migrations, session_migrations_with_tables};

/// 每次新建会话顺带清理的过期行批次上限，避免独立后台任务或一次性锁住整张表。
const EXPIRED_SWEEP_BATCH: u64 = 64;
/// 每累计新建 32 条会话触发一次过期行清理，避免匿名突发流量下每次 `create` 都同步执行双表 `DELETE`。
const SWEEP_EVERY_WRITES: u64 = 32;

/// 基于 SQL 数据库（SQLite、PostgreSQL、MySQL）的会话存储后端。
/// 表结构由 [`SqlSessionStore::migrate`] 或 [`SqlSessionStore::migrate_with_tables`] 初始化，到期判定基于应用时钟，过期行在新建会话时按写入次数节流分批回收。
#[derive(Clone)]
pub struct SqlSessionStore {
    database: DatabaseConnection,
    process_local: bool,
    namespace: Option<String>,
    tables: SessionTables,
    writes: Arc<AtomicU64>,
}

impl std::fmt::Debug for SqlSessionStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SqlSessionStore")
            .field("backend", &self.database.get_database_backend())
            .field("process_local", &self.process_local)
            .field("namespace", &self.namespace)
            .field("tables", &self.tables)
            .finish()
    }
}

impl SqlSessionStore {
    /// 基于已连接的 [`DatabaseConnection`] 构造存储；SQLite 连接会探测是否处于进程内内存模式。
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
            namespace: None,
            tables: SessionTables::default(),
            writes: Arc::new(AtomicU64::new(0)),
        })
    }

    /// 绑定自定义物理表名（逐表覆写并校验合法性与互异性）。
    pub fn with_tables(mut self, tables: SessionTables) -> Result<Self, TableNameError> {
        tables.validate()?;
        self.tables = tables;
        Ok(self)
    }

    /// 按统一前缀生成会话物理表名（`<prefix>_session_records` 与 `<prefix>_session_leases`）。
    pub fn with_table_prefix(self, prefix: impl AsRef<str>) -> Result<Self, TableNameError> {
        self.with_tables(SessionTables::with_prefix(prefix.as_ref())?)
    }

    /// 返回当前生效的物理表名配置。
    pub fn tables(&self) -> &SessionTables {
        &self.tables
    }

    /// 为 SQL 会话存储绑定逻辑命名空间；同一命名空间共享记录，不同命名空间经 SHA-256 哈希后互不冲突且保持 64 位主键长度。
    pub fn with_namespace(mut self, namespace: impl Into<String>) -> Self {
        let ns = namespace.into();
        self.namespace = (!ns.is_empty()).then_some(ns);
        self
    }

    pub(super) fn storage_id(&self, key: SessionKey) -> String {
        match &self.namespace {
            None => key.to_string(),
            Some(ns) => {
                let mut hasher = Sha256::new();
                hasher.update(ns.as_bytes());
                hasher.update(b":");
                hasher.update(key.to_string().as_bytes());
                const_hex::encode(hasher.finalize())
            }
        }
    }

    /// 使用默认表名幂等创建会话记录表、并发租约表及其过期时间索引；PostgreSQL 下多实例并发迁移由 advisory lock 串行化。
    pub async fn migrate(database: &DatabaseConnection) -> session_store::Result<()> {
        schema::migrate(database, &SessionTables::default()).await
    }

    /// 使用自定义表名配置幂等创建会话记录表、并发租约表及其过期时间索引。
    pub async fn migrate_with_tables(
        database: &DatabaseConnection,
        tables: &SessionTables,
    ) -> session_store::Result<()> {
        schema::migrate(database, tables).await
    }

    /// 使用当前 store 绑定的表名配置幂等执行建表迁移。
    pub async fn migrate_tables(&self) -> session_store::Result<()> {
        schema::migrate(&self.database, &self.tables).await
    }

    /// 底层连接为进程内内存 SQLite 数据库时返回 `true`。
    pub fn is_process_local(&self) -> bool {
        self.process_local
    }

    fn backend(&self) -> DbBackend {
        self.database.get_database_backend()
    }

    async fn sweep(&self) -> session_store::Result<()> {
        let now_ms = kxed_utils::time::now_unix_ms_i64();
        self.sweep_table(&self.tables.records, "expires_at", now())
            .await?;
        self.sweep_table(&self.tables.leases, "expires_unix_ms", now_ms)
            .await
    }

    async fn sweep_table(&self, table: &str, column: &str, now: i64) -> session_store::Result<()> {
        let expired = Expr::col(column.to_owned()).lte(now);
        let mut delete = Query::delete();
        delete.from_table(table.to_owned());
        if self.backend() == DbBackend::MySql {
            // MySQL 不允许在 DELETE 子查询中带 LIMIT 引用同表，直接使用原生 DELETE ... LIMIT。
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

async fn in_memory(database: &DatabaseConnection) -> session_store::Result<bool> {
    let identity = kxed_core::database::database_identity(database)
        .await
        .map_err(unavailable)?;
    Ok(identity.is_none())
}

fn now() -> i64 {
    seconds(kxed_core::clock::now())
}

/// 将记录到期时刻换算为应用时钟（`kxed_core::clock`）时间，使测试时钟前移时 SQL 记录同步到期。
fn stored_expiry(expiry: OffsetDateTime) -> i64 {
    let app = kxed_core::clock::now();
    let real = std::time::SystemTime::now();
    let skew = match app.duration_since(real) {
        Ok(ahead) => ahead.as_secs_f64().round() as i64,
        Err(behind) => -(behind.duration().as_secs_f64().round() as i64),
    };
    expiry.unix_timestamp().saturating_add(skew)
}

fn seconds(time: std::time::SystemTime) -> i64 {
    match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(since) => i64::try_from(since.as_secs()).unwrap_or(i64::MAX),
        Err(before) => -i64::try_from(before.duration().as_secs()).unwrap_or(i64::MAX),
    }
}

/// 屏蔽底层数据库驱动的 SQL 与连接串细节，仅记录故障类别并返回固定错误消息。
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

/// 过期清理失败只计指标并按进程每 10 秒限频告警，不阻塞新会话写入。
fn sweep_failed() {
    crate::session::metrics::count_sweep_failure();
    #[cfg(not(kxed_loom))]
    {
        static ANCHOR: OnceLock<Instant> = OnceLock::new();
        static ANNOUNCE: Announce = Announce::new();
        let now = ANCHOR.get_or_init(Instant::now).elapsed().as_secs();
        if let Some(suppressed) = ANNOUNCE.enter(now, 10) {
            tracing::warn!(
                suppressed,
                "expired session sweep failed; the new session is still written"
            );
        }
    }
}

impl SessionBackend for SqlSessionStore {
    async fn create(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<bool> {
        let count = self.writes.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        if count.is_multiple_of(SWEEP_EVERY_WRITES) && self.sweep().await.is_err() {
            sweep_failed();
        }
        let values = [
            self.storage_id(key).into(),
            record.bytes.clone().into(),
            stored_expiry(record.expiry).into(),
        ];
        let result = if self.backend() == DbBackend::MySql {
            let sql = format!(
                "INSERT IGNORE INTO {} (id, bytes, expires_at) VALUES (?, ?, ?)",
                self.tables.records
            );
            let statement = Statement::from_sql_and_values(DbBackend::MySql, sql, values);
            self.database.execute_raw(statement).await
        } else {
            let insert = Query::insert()
                .into_table(self.tables.records.clone())
                .columns(["id", "bytes", "expires_at"])
                .values_panic(values.map(Expr::val))
                .on_conflict(OnConflict::column("id").do_nothing().to_owned())
                .to_owned();
            self.database.execute(&insert).await
        };
        Ok(result.map_err(unavailable)?.rows_affected() == 1)
    }

    /// 仅更新仍未过期的记录行，防止已注销或过期会话被晚到的并发保存恢复。
    async fn save(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<()> {
        let update = Query::update()
            .table(self.tables.records.clone())
            .value("bytes", record.bytes.clone())
            .value("expires_at", stored_expiry(record.expiry))
            .and_where(Expr::col("id").eq(self.storage_id(key)))
            .and_where(Expr::col("expires_at").gt(now()))
            .to_owned();
        self.database.execute(&update).await.map_err(unavailable)?;
        Ok(())
    }

    /// 在 SQL 层判断字节长度，超限记录直接返回 `NULL`，避免将大字段拉入应用内存。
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
            .from(self.tables.records.clone())
            .and_where(Expr::col("id").eq(self.storage_id(key)))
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
            .from_table(self.tables.records.clone())
            .and_where(Expr::col("id").eq(self.storage_id(key)))
            .to_owned();
        self.database.execute(&delete).await.map_err(unavailable)?;
        Ok(())
    }

    async fn count(&self) -> session_store::Result<Option<u64>> {
        let select = Query::select()
            .expr_as(Func::count(Expr::col("id")), "live")
            .from(self.tables.records.clone())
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
