//! MySQL / TiDB 连接池级方言缓存：与建连探测共享同一原子状态，供事务登记合并 TiDB 会话读取使用。
//! 按 `Weak<MySqlConnectOptions>` 弱引用索引，池释放或重设连接选项时自动淘汰旧项，不泄漏内存。

#[cfg(feature = "seaorm-mysql")]
use super::tidb_preset::TidbPresetRuntime;
use crate::seaorm::config::TiDbSessionPresetConfig;
use sea_orm::DatabaseConnection;

#[cfg(feature = "seaorm-mysql")]
use std::sync::atomic::{AtomicU8, Ordering};
#[cfg(feature = "seaorm-mysql")]
use std::sync::{Arc, OnceLock, RwLock, Weak};

#[cfg(feature = "seaorm-mysql")]
pub(crate) const MYSQL_DIALECT_UNKNOWN: u8 = 0;
#[cfg(any(feature = "seaorm-mysql", all(test, feature = "seaorm-sqlite")))]
pub(crate) const MYSQL_DIALECT_MYSQL: u8 = 1;
#[cfg(any(feature = "seaorm-mysql", all(test, feature = "seaorm-sqlite")))]
pub(crate) const MYSQL_DIALECT_TIDB: u8 = 2;
#[cfg(feature = "seaorm-mysql")]
pub(crate) const MYSQL_DIALECT_TIDB_NO_FAIR_LOCKING: u8 = 3;

#[cfg(any(feature = "seaorm-mysql", all(test, feature = "seaorm-sqlite")))]
pub(crate) fn classify_mysql_dialect(version: &str) -> u8 {
    match kxed_core::audit::SqlDialect::from_mysql_version(version) {
        kxed_core::audit::SqlDialect::TiDb => MYSQL_DIALECT_TIDB,
        _ => MYSQL_DIALECT_MYSQL,
    }
}

#[cfg(feature = "seaorm-mysql")]
pub(crate) const fn is_tidb_dialect(code: u8) -> bool {
    matches!(
        code,
        MYSQL_DIALECT_TIDB | MYSQL_DIALECT_TIDB_NO_FAIR_LOCKING
    )
}

#[cfg(feature = "seaorm-mysql")]
pub(crate) const fn should_combine_tidb_session_read(code: u8) -> bool {
    code == MYSQL_DIALECT_TIDB
}

/// 建连钩子与事务登记共享的池级方言与会话预设句柄；未启用 `seaorm-mysql` 时为零大小空实现。
#[derive(Clone)]
pub(crate) struct PoolDialectHandle {
    #[cfg(feature = "seaorm-mysql")]
    state: Arc<AtomicU8>,
    #[cfg(feature = "seaorm-mysql")]
    preset: Arc<TidbPresetRuntime>,
}

impl PoolDialectHandle {
    pub(crate) fn new(preset: TiDbSessionPresetConfig) -> Self {
        #[cfg(not(feature = "seaorm-mysql"))]
        let _ = preset;
        Self {
            #[cfg(feature = "seaorm-mysql")]
            state: Arc::new(AtomicU8::new(MYSQL_DIALECT_UNKNOWN)),
            #[cfg(feature = "seaorm-mysql")]
            preset: Arc::new(TidbPresetRuntime::new(preset)),
        }
    }

    #[cfg(feature = "seaorm-mysql")]
    pub(crate) fn state(&self) -> Arc<AtomicU8> {
        self.state.clone()
    }

    #[cfg(feature = "seaorm-mysql")]
    pub(crate) fn preset(&self) -> Arc<TidbPresetRuntime> {
        self.preset.clone()
    }

    pub(crate) fn enrich_connect_error(&self, error: sea_orm::DbErr) -> sea_orm::DbErr {
        #[cfg(feature = "seaorm-mysql")]
        {
            super::tidb_preset::enrich_reject_error(error, &self.preset)
        }
        #[cfg(not(feature = "seaorm-mysql"))]
        {
            error
        }
    }

    /// 将连接池与建连钩子共用的方言及会话预设状态登记到全局弱引用表；非 MySQL 池或 Mock/Proxy 连接安全忽略。
    pub(crate) fn bind(&self, connection: &DatabaseConnection) {
        #[cfg(feature = "seaorm-mysql")]
        if let Some(pool) = mysql_pool_of(connection) {
            let opts = pool.connect_options();
            let mut entries = registry().write().unwrap_or_else(|e| e.into_inner());
            entries.retain(|entry| entry.key.strong_count() > 0);
            if let Some(existing) = entries
                .iter_mut()
                .find(|entry| std::ptr::eq(entry.key.as_ptr(), Arc::as_ptr(&opts)))
            {
                existing.state = self.state.clone();
                existing.preset = self.preset.clone();
            } else {
                entries.push(PoolDialectEntry {
                    key: Arc::downgrade(&opts),
                    state: self.state.clone(),
                    preset: self.preset.clone(),
                });
            }
        }
        #[cfg(not(feature = "seaorm-mysql"))]
        let _ = connection;
    }
}

#[cfg(feature = "seaorm-mysql")]
struct PoolDialectEntry {
    key: Weak<sea_orm::sqlx::mysql::MySqlConnectOptions>,
    state: Arc<AtomicU8>,
    preset: Arc<TidbPresetRuntime>,
}

#[cfg(feature = "seaorm-mysql")]
fn registry() -> &'static RwLock<Vec<PoolDialectEntry>> {
    static REGISTRY: OnceLock<RwLock<Vec<PoolDialectEntry>>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(Vec::new()))
}

#[cfg(feature = "seaorm-mysql")]
fn mysql_pool_of(db: &DatabaseConnection) -> Option<&sea_orm::sqlx::MySqlPool> {
    match &db.inner {
        sea_orm::DatabaseConnectionType::SqlxMySqlPoolConnection(_) => {
            Some(db.get_mysql_connection_pool())
        }
        _ => None,
    }
}

#[cfg(feature = "seaorm-mysql")]
pub(crate) fn lookup_mysql(db: &DatabaseConnection) -> u8 {
    let Some(pool) = mysql_pool_of(db) else {
        return MYSQL_DIALECT_UNKNOWN;
    };
    let opts = pool.connect_options();
    let entries = registry().read().unwrap_or_else(|e| e.into_inner());
    entries
        .iter()
        .find(|entry| std::ptr::eq(entry.key.as_ptr(), Arc::as_ptr(&opts)))
        .map_or(MYSQL_DIALECT_UNKNOWN, |entry| {
            entry.state.load(Ordering::Acquire)
        })
}

#[cfg(feature = "seaorm-mysql")]
pub(crate) fn lookup_tidb_preset(db: &DatabaseConnection) -> Option<Arc<TidbPresetRuntime>> {
    let pool = mysql_pool_of(db)?;
    let opts = pool.connect_options();
    let entries = registry().read().unwrap_or_else(|e| e.into_inner());
    entries
        .iter()
        .find(|entry| std::ptr::eq(entry.key.as_ptr(), Arc::as_ptr(&opts)))
        .map(|entry| Arc::clone(&entry.preset))
}

#[cfg(feature = "seaorm-mysql")]
pub(crate) fn record_mysql(db: &DatabaseConnection, state: u8) {
    let Some(pool) = mysql_pool_of(db) else {
        return;
    };
    let opts = pool.connect_options();
    let mut entries = registry().write().unwrap_or_else(|e| e.into_inner());
    entries.retain(|entry| entry.key.strong_count() > 0);
    if let Some(existing) = entries
        .iter()
        .find(|entry| std::ptr::eq(entry.key.as_ptr(), Arc::as_ptr(&opts)))
    {
        existing.state.store(state, Ordering::Release);
    } else {
        entries.push(PoolDialectEntry {
            key: Arc::downgrade(&opts),
            state: Arc::new(AtomicU8::new(state)),
            preset: Arc::new(TidbPresetRuntime::disabled()),
        });
    }
}

/// 由 `SeaOrmPlugin::start` 等启动探测路径写入已确认方言；TiDB 仅从未知态升级，不覆盖已降级的无 fair_locking 状态。
#[cfg(feature = "seaorm-mysql")]
pub(crate) fn record_sql_dialect(db: &DatabaseConnection, dialect: kxed_core::audit::SqlDialect) {
    let Some(pool) = mysql_pool_of(db) else {
        return;
    };
    let target = match dialect {
        kxed_core::audit::SqlDialect::TiDb => MYSQL_DIALECT_TIDB,
        kxed_core::audit::SqlDialect::MySql => MYSQL_DIALECT_MYSQL,
        _ => return,
    };
    let opts = pool.connect_options();
    let mut entries = registry().write().unwrap_or_else(|e| e.into_inner());
    entries.retain(|entry| entry.key.strong_count() > 0);
    if let Some(existing) = entries
        .iter()
        .find(|entry| std::ptr::eq(entry.key.as_ptr(), Arc::as_ptr(&opts)))
    {
        if target == MYSQL_DIALECT_TIDB {
            let _ = existing.state.compare_exchange(
                MYSQL_DIALECT_UNKNOWN,
                MYSQL_DIALECT_TIDB,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
        } else {
            existing.state.store(target, Ordering::Release);
        }
    } else {
        entries.push(PoolDialectEntry {
            key: Arc::downgrade(&opts),
            state: Arc::new(AtomicU8::new(target)),
            preset: Arc::new(TidbPresetRuntime::disabled()),
        });
    }
}
