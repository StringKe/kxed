//! 覆盖表 `kxed_features`：每行是一个开关在一个 scope 上的强制开或关，全局覆盖的 scope 是空串。
//! 表在 `SeaOrmPlugin` 的库里，全部进程读同一份。

mod schema;

pub(crate) use schema::{FeaturesScopeWidth, FeaturesTables, FeaturesWriteLock};

use crate::features::FeaturesError;
use crate::seaorm::audit;
use crate::seaorm::sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, DbErr,
    SqliteTransactionMode, Statement, TransactionOptions, TransactionTrait, Value,
};
use serde_json::json;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub const FEATURES_TABLE: &str = "kxed_features";
pub(super) const WRITE_LOCK_TABLE: &str = "kxed_features_write_lock";

/// 覆盖表的行数上限，服务进程每次重读把全部覆盖读进内存；满了以后只能改写已有的行。
pub const MAX_OVERRIDES: usize = 10_000;

/// 一行覆盖；`scope` 为空串的是全局覆盖。
pub(crate) struct OverrideRow {
    pub feature: String,
    pub scope: String,
    pub active: bool,
}

pub(crate) struct FeatureStore {
    db: Arc<DatabaseConnection>,
    audited: bool,
}

impl FeatureStore {
    pub(crate) fn new(db: Arc<DatabaseConnection>, audited: bool) -> Self {
        Self { db, audited }
    }

    /// 越限时拒绝整份快照，避免截断成功发布，也避免无界加载。
    pub(crate) async fn load(&self) -> Result<Vec<OverrideRow>, FeaturesError> {
        let limit = MAX_OVERRIDES + 1;
        let sql = format!("SELECT feature, scope, active FROM {FEATURES_TABLE} ORDER BY feature, scope LIMIT {limit}");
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
                Ok(OverrideRow {
                    feature: row.try_get_by_index::<String>(0).map_err(decode)?,
                    scope: row.try_get_by_index::<String>(1).map_err(decode)?,
                    active: row.try_get_by_index::<i32>(2).map_err(decode)? != 0,
                })
            })
            .collect()
    }

    pub(crate) async fn write(
        &self,
        feature: &str,
        scope: &str,
        active: bool,
    ) -> Result<(), FeaturesError> {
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
        // 翻转而非空更新，让 TiDB 乐观事务也在提交时检测同一锁行的写冲突。
        let lock = format!("UPDATE {WRITE_LOCK_TABLE} SET revision = 1 - revision WHERE id = 1");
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
            format!("SELECT 1 FROM {FEATURES_TABLE} WHERE feature = ? AND scope = ?{locking}");
        let exists = transaction
            .query_one_raw(self.statement(&exists, vec![feature.into(), scope.into()]))
            .await
            .map_err(failed("feature lookup"))?
            .is_some();
        if !exists {
            // TiDB 的普通 COUNT 仍读事务开始时的快照，必须用锁读取得排队后的最新容量。
            let capacity = format!("SELECT 1 FROM {FEATURES_TABLE} LIMIT {MAX_OVERRIDES}{locking}");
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
                    "UPDATE {FEATURES_TABLE} SET active = ?, updated_at = ? WHERE feature = ? AND scope = ?"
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
                    "INSERT INTO {FEATURES_TABLE} (feature, scope, active, updated_at) VALUES (?, ?, ?, ?)"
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
    pub(crate) async fn remove(&self, feature: &str, scope: &str) -> Result<bool, FeaturesError> {
        let delete = format!("DELETE FROM {FEATURES_TABLE} WHERE feature = ? AND scope = ?");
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
        audit::record(transaction, FEATURES_TABLE, action, detail)
            .await
            .map_err(failed("feature audit record"))
    }

    fn backend(&self) -> DbBackend {
        self.db.get_database_backend()
    }

    /// 语句统一用 `?` 书写，PostgreSQL 在这里改写为 `$n`；本模块语句的字面量里没有问号。
    fn statement(&self, sql: &str, values: Vec<Value>) -> Statement {
        let backend = self.backend();
        if backend != DbBackend::Postgres {
            return Statement::from_sql_and_values(backend, sql, values);
        }
        let mut text = String::with_capacity(sql.len() + 8);
        let mut position = 0_usize;
        for character in sql.chars() {
            if character == '?' {
                position += 1;
                text.push('$');
                text.push_str(&position.to_string());
            } else {
                text.push(character);
            }
        }
        Statement::from_sql_and_values(backend, text, values)
    }
}

fn failed(operation: &'static str) -> impl Fn(DbErr) -> FeaturesError {
    move |error| FeaturesError::database(operation, &error)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}
