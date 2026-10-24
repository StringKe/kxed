//! 覆盖表 `kxed_features`：每行是一个开关在一个 scope 上的强制开或关，全局覆盖的 scope 是空串。
//! 表在 `SeaOrmPlugin` 的库里，全部进程读同一份。

mod schema;

pub(crate) use schema::FeaturesTables;

use crate::FeaturesError;
use kxed_plugin_seaorm::sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, DbErr, Statement, Value,
};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub const FEATURES_TABLE: &str = "kxed_features";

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
}

impl FeatureStore {
    pub(crate) fn new(db: Arc<DatabaseConnection>) -> Self {
        Self { db }
    }

    /// 缺表或缺列时语句失败，服务进程的启动据此指向迁移。按主键序至多读 `MAX_OVERRIDES` 行；各进程截在同一处，超出的行在每个进程里都不生效。
    pub(crate) async fn load(&self) -> Result<Vec<OverrideRow>, FeaturesError> {
        let sql = format!("SELECT feature, scope, active FROM {FEATURES_TABLE} ORDER BY feature, scope LIMIT {MAX_OVERRIDES}");
        let rows = self
            .db
            .query_all_raw(Statement::from_string(self.backend(), sql));
        let rows = rows.await.map_err(failed("feature load"))?;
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

    /// 先改写已有的行；没有这一行时检查行数上限再插入，并发插入同一行时按主键冲突改写。
    pub(crate) async fn write(
        &self,
        feature: &str,
        scope: &str,
        active: bool,
    ) -> Result<(), FeaturesError> {
        let now = now_ms();
        let update = format!("UPDATE {FEATURES_TABLE} SET active = ?, updated_at = ? WHERE feature = ? AND scope = ?");
        let values = vec![
            i32::from(active).into(),
            now.into(),
            feature.into(),
            scope.into(),
        ];
        let updated = self
            .db
            .execute_raw(self.statement(&update, values))
            .await
            .map_err(failed("feature update"))?;
        if updated.rows_affected() > 0 {
            return Ok(());
        }
        if self.count().await? >= MAX_OVERRIDES as i64 {
            return Err(FeaturesError::OverridesExhausted);
        }
        let upsert = match self.backend() {
            DbBackend::MySql => "ON DUPLICATE KEY UPDATE active = VALUES(active), updated_at = VALUES(updated_at)",
            _ => "ON CONFLICT (feature, scope) DO UPDATE SET active = excluded.active, updated_at = excluded.updated_at",
        };
        let insert = format!("INSERT INTO {FEATURES_TABLE} (feature, scope, active, updated_at) VALUES (?, ?, ?, ?) {upsert}");
        let values = vec![
            feature.into(),
            scope.into(),
            i32::from(active).into(),
            now.into(),
        ];
        self.db
            .execute_raw(self.statement(&insert, values))
            .await
            .map(drop)
            .map_err(failed("feature insert"))
    }

    /// 返回这一行原来是否存在。
    pub(crate) async fn remove(&self, feature: &str, scope: &str) -> Result<bool, FeaturesError> {
        let delete = format!("DELETE FROM {FEATURES_TABLE} WHERE feature = ? AND scope = ?");
        let deleted = self
            .db
            .execute_raw(self.statement(&delete, vec![feature.into(), scope.into()]))
            .await
            .map_err(failed("feature delete"))?;
        Ok(deleted.rows_affected() > 0)
    }

    async fn count(&self) -> Result<i64, FeaturesError> {
        let sql = format!("SELECT COUNT(*) FROM {FEATURES_TABLE}");
        let row = self
            .db
            .query_one_raw(Statement::from_string(self.backend(), sql));
        let row = row.await.map_err(failed("feature count"))?;
        match row {
            Some(row) => row
                .try_get_by_index::<i64>(0)
                .map_err(failed("feature count decoding")),
            None => Ok(0),
        }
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
