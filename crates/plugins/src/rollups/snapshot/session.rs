use crate::rollups::error::RollupError;
use crate::seaorm::SqlDialect;
use crate::seaorm::TidbSnapshotDirtyGuard;
use async_trait::async_trait;
use sea_orm::prelude::DateTimeUtc;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use std::sync::Arc;

pub(crate) const TIDB_RESET_SNAPSHOT_SQL: &str = "SET SESSION tidb_snapshot = ''";

/// 快照读期间可采集的数据库资源用量（如 TiDB RU 消耗扩展点）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SnapshotUsage {
    pub ru_consumption: Option<f64>,
    pub ru_v2_consumption: Option<f64>,
}

/// 快照用量采集扩展 trait；TiDB 生产部署可按需注入 RU 采集实现。
#[async_trait]
pub trait SnapshotUsageCollector: Send + Sync {
    async fn collect(&self, txn: &DatabaseTransaction, dialect: SqlDialect) -> SnapshotUsage;
}

/// 默认用量采集器（无额外开销）。
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopSnapshotUsageCollector;

#[async_trait]
impl SnapshotUsageCollector for NoopSnapshotUsageCollector {
    async fn collect(&self, _txn: &DatabaseTransaction, _dialect: SqlDialect) -> SnapshotUsage {
        SnapshotUsage::default()
    }
}

/// 传给 `RollupSpec::recompute` 与 `day_slices` 的只读一致快照上下文。
pub struct SnapshotCtx<'a> {
    txn: &'a DatabaseTransaction,
    moment: DateTimeUtc,
    dialect: SqlDialect,
}

impl<'a> SnapshotCtx<'a> {
    pub fn new(txn: &'a DatabaseTransaction, moment: DateTimeUtc, dialect: SqlDialect) -> Self {
        Self {
            txn,
            moment,
            dialect,
        }
    }

    /// 只读快照事务连接，用于执行 SeaORM 查询。
    pub fn txn(&self) -> &'a DatabaseTransaction {
        self.txn
    }

    /// 本次快照对应的截至时刻 `C`，口径中判断到期、成熟时均应读取此值而非系统时钟。
    pub fn moment(&self) -> DateTimeUtc {
        self.moment
    }

    /// 当前底层数据库方言。
    pub fn dialect(&self) -> SqlDialect {
        self.dialect
    }

    /// MySQL 与 TiDB 返回 `USE INDEX (<hint>)` 提示，其余方言返回空串。
    pub fn index_hint_clause(&self, index: Option<&str>) -> String {
        match (self.dialect, index) {
            (SqlDialect::MySql | SqlDialect::TiDb, Some(name)) if is_safe_ident(name) => {
                format!(" USE INDEX (`{name}`)")
            }
            _ => String::new(),
        }
    }
}

/// 已开启的只读快照事务句柄；TiDB 会话级历史快照回退路径受脏标记追踪，正常结束、显式中止与意外丢弃均会尝试复位 `tidb_snapshot`。
pub struct SnapshotSession {
    txn: Option<DatabaseTransaction>,
    moment: DateTimeUtc,
    dialect: SqlDialect,
    tidb_snapshot_dirty: bool,
    tidb_snapshot_guard: Option<TidbSnapshotDirtyGuard<'static>>,
    usage_collector: Arc<dyn SnapshotUsageCollector>,
}

impl SnapshotSession {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn new(
        txn: DatabaseTransaction,
        moment: DateTimeUtc,
        dialect: SqlDialect,
        tidb_snapshot_dirty: bool,
        usage_collector: Arc<dyn SnapshotUsageCollector>,
    ) -> Self {
        let guard = tidb_snapshot_dirty.then(TidbSnapshotDirtyGuard::enter);
        Self::with_dirty_guard(txn, moment, dialect, guard, usage_collector)
    }

    pub(super) fn with_dirty_guard(
        txn: DatabaseTransaction,
        moment: DateTimeUtc,
        dialect: SqlDialect,
        tidb_snapshot_guard: Option<TidbSnapshotDirtyGuard<'static>>,
        usage_collector: Arc<dyn SnapshotUsageCollector>,
    ) -> Self {
        Self {
            txn: Some(txn),
            moment,
            dialect,
            tidb_snapshot_dirty: tidb_snapshot_guard.is_some(),
            tidb_snapshot_guard,
            usage_collector,
        }
    }

    pub fn ctx(&self) -> SnapshotCtx<'_> {
        let txn = self.txn.as_ref().expect("snapshot session is active");
        SnapshotCtx::new(txn, self.moment, self.dialect)
    }

    pub fn moment(&self) -> DateTimeUtc {
        self.moment
    }

    pub fn dialect(&self) -> SqlDialect {
        self.dialect
    }

    /// 当前连接是否仍带有未复位的会话级 `tidb_snapshot` 脏状态。
    pub fn is_tidb_snapshot_dirty(&self) -> bool {
        self.tidb_snapshot_dirty
    }

    /// 采集可选用量、复位 TiDB 会话快照（若有）并提交释放只读事务。
    pub async fn finish(mut self) -> Result<SnapshotUsage, RollupError> {
        let txn = self.txn.take().expect("snapshot session is active");
        let usage = self.usage_collector.collect(&txn, self.dialect).await;
        if self.tidb_snapshot_dirty {
            if let Err(error) = txn.execute_unprepared(TIDB_RESET_SNAPSHOT_SQL).await {
                tracing::warn!(
                    error = %error,
                    "failed to reset tidb_snapshot while finishing rollup snapshot"
                );
                drop(self.tidb_snapshot_guard.take());
                let _ = txn.rollback().await;
                return Err(RollupError::database("reset tidb_snapshot", &error));
            }
            self.tidb_snapshot_dirty = false;
            if let Some(guard) = self.tidb_snapshot_guard.as_mut() {
                guard.mark_clean();
            }
        }
        txn.commit()
            .await
            .map_err(|error| RollupError::database("finish rollup snapshot", &error))?;
        Ok(usage)
    }

    /// 异常提前退出时显式复位 TiDB 会话快照并回滚只读事务，避免脏连接回池。
    pub async fn abort(mut self) -> Result<(), RollupError> {
        let Some(txn) = self.txn.take() else {
            return Ok(());
        };
        if self.tidb_snapshot_dirty {
            if let Err(error) = txn.execute_unprepared(TIDB_RESET_SNAPSHOT_SQL).await {
                tracing::warn!(
                    error = %error,
                    "failed to reset tidb_snapshot while aborting rollup snapshot"
                );
                drop(self.tidb_snapshot_guard.take());
                let _ = txn.rollback().await;
                return Err(RollupError::database("reset tidb_snapshot", &error));
            }
            self.tidb_snapshot_dirty = false;
            if let Some(guard) = self.tidb_snapshot_guard.as_mut() {
                guard.mark_clean();
            }
        }
        txn.rollback()
            .await
            .map_err(|error| RollupError::database("abort rollup snapshot", &error))
    }
}

impl Drop for SnapshotSession {
    fn drop(&mut self) {
        if !self.tidb_snapshot_dirty {
            return;
        }
        let Some(txn) = self.txn.take() else {
            return;
        };
        let mut guard = self.tidb_snapshot_guard.take();
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                tracing::warn!(
                    "rollup snapshot session dropped with dirty tidb_snapshot; scheduling async reset"
                );
                runtime.spawn(async move {
                    match txn.execute_unprepared(TIDB_RESET_SNAPSHOT_SQL).await {
                        Ok(_) => {
                            if let Some(guard) = guard.as_mut() {
                                guard.mark_clean();
                            }
                        }
                        Err(error) => {
                            drop(guard.take());
                            tracing::warn!(
                                error = %error,
                                "async reset of dropped dirty tidb_snapshot failed; pool release will enforce cleanup"
                            );
                        }
                    }
                    let _ = txn.rollback().await;
                });
            }
            Err(_) => {
                drop(guard);
                tracing::warn!(
                    "rollup snapshot session dropped with dirty tidb_snapshot without a tokio runtime; pool release will enforce cleanup"
                );
            }
        }
    }
}

fn is_safe_ident(ident: &str) -> bool {
    !ident.is_empty()
        && ident.len() <= 64
        && ident
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}
