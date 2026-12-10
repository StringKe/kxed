//! 特性开关覆盖存储契约 [`FeatureFlagStore`] 与默认 SeaORM 实现 [`SqlFeatureFlagStore`]。

mod schema;

pub(crate) use schema::{create_features_statement, create_write_lock_statements};

use crate::seaorm::audit::history::{record_with, AuditTables};
use crate::seaorm::sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, DbErr,
    SqliteTransactionMode, Statement, TransactionOptions, TransactionTrait, Value,
};
use crate::settings::flags::FeaturesError;
use crate::settings::tables::{SettingsTables, DEFAULT_FEATURES_TABLE};
use serde_json::json;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub const FEATURES_TABLE: &str = DEFAULT_FEATURES_TABLE;

/// 覆盖表的行数上限，服务进程每次重读把全部覆盖读进内存；满了以后只能改写已有的行。
pub const MAX_OVERRIDES: usize = 10_000;

/// 一行覆盖；`scope` 为空串的是全局覆盖。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeatureOverrideRow {
    pub feature: String,
    pub scope: String,
    pub active: bool,
}

pub(crate) type OverrideRow = FeatureOverrideRow;

/// [`FeatureFlagStore`] 异步方法返回的装箱 Future。
pub type FeatureStoreFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 运行期特性开关覆盖存储契约。
pub trait FeatureFlagStore: Send + Sync {
    /// 加载全部强制覆盖行。
    fn load(&self) -> FeatureStoreFuture<'_, Result<Vec<FeatureOverrideRow>, FeaturesError>>;

    /// 写入或更新一条覆盖（`scope` 为空串表示全局覆盖）。
    fn write(
        &self,
        feature: &str,
        scope: &str,
        active: bool,
    ) -> FeatureStoreFuture<'_, Result<(), FeaturesError>>;

    /// 删除一条覆盖，返回是否实际移除了记录。
    fn remove(
        &self,
        feature: &str,
        scope: &str,
    ) -> FeatureStoreFuture<'_, Result<bool, FeaturesError>>;
}

/// 基于 SeaORM 连接与可配 [`SettingsTables`] 的默认 [`FeatureFlagStore`] 实现。
#[derive(Clone)]
pub struct SqlFeatureFlagStore {
    db: Arc<DatabaseConnection>,
    tables: SettingsTables,
    audited: bool,
    audit_tables: AuditTables,
}

impl SqlFeatureFlagStore {
    pub fn new(db: Arc<DatabaseConnection>, tables: SettingsTables) -> Self {
        Self {
            db,
            tables,
            audited: false,
            audit_tables: AuditTables::default(),
        }
    }

    pub fn with_default_tables(db: Arc<DatabaseConnection>) -> Self {
        Self::new(db, SettingsTables::default())
    }

    pub fn with_audit_log(mut self, audited: bool) -> Self {
        self.audited = audited;
        self
    }

    pub fn with_audit_tables(mut self, audit_tables: AuditTables) -> Self {
        self.audit_tables = audit_tables;
        self
    }

    pub fn tables(&self) -> &SettingsTables {
        &self.tables
    }

    /// 越限时拒绝整份快照，避免截断成功发布，也避免无界加载。
    async fn load_rows(&self) -> Result<Vec<FeatureOverrideRow>, FeaturesError> {
        self.tables
            .validate()
            .map_err(|err| FeaturesError::Storage(err.to_string()))?;
        let table = &self.tables.features;
        let limit = MAX_OVERRIDES + 1;
        let sql = format!(
            "SELECT feature, scope, active FROM {table} ORDER BY feature, scope LIMIT {limit}"
        );
        let rows = self
            .db
            .query_all_raw(Statement::from_string(self.backend(), sql));
        let rows = rows.await.map_err(failed("feature load"))?;
        if rows.len() > MAX_OVERRIDES {
            return Err(FeaturesError::OverridesExhausted);
        }
        rows.iter()
            .map(|row| {
                let decode = |error: DbErr| FeaturesError::database("feature row decoding", &error);
                Ok(FeatureOverrideRow {
                    feature: row.try_get_by_index::<String>(0).map_err(decode)?,
                    scope: row.try_get_by_index::<String>(1).map_err(decode)?,
                    active: row.try_get_by_index::<i32>(2).map_err(decode)? != 0,
                })
            })
            .collect()
    }

    async fn write_row(
        &self,
        feature: &str,
        scope: &str,
        active: bool,
    ) -> Result<(), FeaturesError> {
        self.tables
            .validate()
            .map_err(|err| FeaturesError::Storage(err.to_string()))?;
        let options = TransactionOptions {
            sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
            ..TransactionOptions::default()
        };
        let transaction = self
            .db
            .begin_with_options(options)
            .await
            .map_err(failed("feature transaction"))?;
        match self
            .write_locked(&transaction, feature, scope, active)
            .await
        {
            Ok(()) => transaction.commit().await.map_err(failed("feature commit")),
            Err(error) => {
                transaction
                    .rollback()
                    .await
                    .map_err(failed("feature rollback"))?;
                Err(error)
            }
        }
    }

    async fn write_locked(
        &self,
        transaction: &DatabaseTransaction,
        feature: &str,
        scope: &str,
        active: bool,
    ) -> Result<(), FeaturesError> {
        let features_table = &self.tables.features;
        let lock_table = &self.tables.features_write_lock;
        // 翻转而非空更新，让 TiDB 乐观事务也在提交时检测同一锁行的写冲突。
        let lock = format!("UPDATE {lock_table} SET revision = 1 - revision WHERE id = 1");
        let locked = transaction
            .execute_raw(Statement::from_string(self.backend(), lock))
            .await
            .map_err(failed("feature write lock"))?;
        if locked.rows_affected() != 1 {
            return Err(FeaturesError::Storage(
                "feature write lock is missing".to_owned(),
            ));
        }
        let locking = if self.backend() == DbBackend::Sqlite {
            ""
        } else {
            " FOR UPDATE"
        };
        let exists =
            format!("SELECT 1 FROM {features_table} WHERE feature = ? AND scope = ?{locking}");
        let exists = transaction
            .query_one_raw(self.statement(&exists, vec![feature.into(), scope.into()]))
            .await
            .map_err(failed("feature lookup"))?
            .is_some();
        if !exists {
            // TiDB 的普通 COUNT 仍读事务开始时的快照，必须用锁读取得排队后的最新容量。
            let capacity = format!("SELECT 1 FROM {features_table} LIMIT {MAX_OVERRIDES}{locking}");
            let rows = transaction
                .query_all_raw(Statement::from_string(self.backend(), capacity))
                .await
                .map_err(failed("feature capacity"))?;
            if rows.len() >= MAX_OVERRIDES {
                return Err(FeaturesError::OverridesExhausted);
            }
        }
        let now = now_ms();
        let (sql, values) = if exists {
            (
                format!(
                    "UPDATE {features_table} SET active = ?, updated_at = ? WHERE feature = ? AND scope = ?"
                ),
                vec![
                    i32::from(active).into(),
                    now.into(),
                    feature.into(),
                    scope.into(),
                ],
            )
        } else {
            (
                format!(
                    "INSERT INTO {features_table} (feature, scope, active, updated_at) VALUES (?, ?, ?, ?)"
                ),
                vec![
                    feature.into(),
                    scope.into(),
                    i32::from(active).into(),
                    now.into(),
                ],
            )
        };
        transaction
            .execute_raw(self.statement(&sql, values))
            .await
            .map_err(failed("feature write"))?;
        let action = if active { "enable" } else { "disable" };
        self.record(transaction, action, feature, scope).await
    }

    /// 返回本次调用是否实际移除了行；开了审计时删除与记录在同一事务里，未删到行时不写记录。
    async fn remove_row(&self, feature: &str, scope: &str) -> Result<bool, FeaturesError> {
        self.tables
            .validate()
            .map_err(|err| FeaturesError::Storage(err.to_string()))?;
        let features_table = &self.tables.features;
        let delete = format!("DELETE FROM {features_table} WHERE feature = ? AND scope = ?");
        let statement = self.statement(&delete, vec![feature.into(), scope.into()]);
        if !self.audited {
            let deleted = self.db.execute_raw(statement).await;
            return Ok(deleted.map_err(failed("feature delete"))?.rows_affected() > 0);
        }
        let transaction = self
            .db
            .begin()
            .await
            .map_err(failed("feature transaction"))?;
        let deleted = transaction.execute_raw(statement).await;
        let removed = deleted.map_err(failed("feature delete"))?.rows_affected() > 0;
        if removed {
            self.record(&transaction, "reset", feature, scope).await?;
        }
        transaction
            .commit()
            .await
            .map_err(failed("feature commit"))?;
        Ok(removed)
    }

    async fn record(
        &self,
        transaction: &DatabaseTransaction,
        action: &str,
        feature: &str,
        scope: &str,
    ) -> Result<(), FeaturesError> {
        if !self.audited {
            return Ok(());
        }
        let scope = Some(scope).filter(|scope| !scope.is_empty());
        let detail = json!({"feature": feature, "scope": scope});
        record_with(
            transaction,
            &self.audit_tables,
            &self.tables.features,
            action,
            detail,
        )
        .await
        .map_err(failed("feature audit record"))
    }

    fn backend(&self) -> DbBackend {
        self.db.get_database_backend()
    }

    /// 语句统一用 `?` 书写，PostgreSQL 在这里改写为 `$n`；本模块语句的字面量里没有问号。
    fn statement(&self, sql: &str, values: Vec<Value>) -> Statement {
        crate::seaorm::sql::statement(self.backend(), sql, values)
    }
}

impl FeatureFlagStore for SqlFeatureFlagStore {
    fn load(&self) -> FeatureStoreFuture<'_, Result<Vec<FeatureOverrideRow>, FeaturesError>> {
        Box::pin(async move { self.load_rows().await })
    }

    fn write(
        &self,
        feature: &str,
        scope: &str,
        active: bool,
    ) -> FeatureStoreFuture<'_, Result<(), FeaturesError>> {
        let feature = feature.to_owned();
        let scope = scope.to_owned();
        Box::pin(async move { self.write_row(&feature, &scope, active).await })
    }

    fn remove(
        &self,
        feature: &str,
        scope: &str,
    ) -> FeatureStoreFuture<'_, Result<bool, FeaturesError>> {
        let feature = feature.to_owned();
        let scope = scope.to_owned();
        Box::pin(async move { self.remove_row(&feature, &scope).await })
    }
}

fn failed(operation: &'static str) -> impl Fn(DbErr) -> FeaturesError {
    move |error| FeaturesError::database(operation, &error)
}

fn now_ms() -> i64 {
    kxed_utils::time::now_unix_ms_i64()
}
