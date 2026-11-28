//! 设置表 `kxed_settings`：每行是一组设置的 JSON 与版本，没有写过的组没有行。表在 `SeaOrmPlugin` 的库里，全部进程读同一份。

mod schema;

pub(crate) use schema::SettingsTables;

use crate::seaorm::audit;
use crate::seaorm::sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, DbErr, SqlErr, Statement, TransactionTrait,
    Value,
};
use crate::settings::SettingsError;
use serde_json::json;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub const SETTINGS_TABLE: &str = "kxed_settings";

/// 一组设置序列化后的字节上限，等于 MySQL `TEXT` 列的容量；服务进程每次重读把全部组读进内存。
pub const MAX_SETTINGS_BYTES: usize = 65_535;

/// 组名列的宽度，与 `#[derive(SettingsGroup)]` 的编译期校验相同。
pub(crate) const NAME_BYTES: usize = 64;

pub(crate) struct Row {
    pub name: String,
    pub payload: String,
    pub version: i64,
}

pub(crate) struct SettingsRows {
    db: Arc<DatabaseConnection>,
    audited: bool,
}

impl SettingsRows {
    pub(crate) fn new(db: Arc<DatabaseConnection>, audited: bool) -> Self {
        Self { db, audited }
    }

    /// 缺表或缺列时语句失败，服务进程的启动据此指向迁移。
    pub(crate) async fn load(&self) -> Result<Vec<Row>, SettingsError> {
        let sql = format!("SELECT name, payload, version FROM {SETTINGS_TABLE} ORDER BY name");
        let rows = self
            .db
            .query_all_raw(Statement::from_string(self.backend(), sql));
        let rows = rows.await.map_err(failed("settings load"))?;
        rows.iter()
            .map(|row| {
                let decode =
                    |error: DbErr| SettingsError::database("settings row decoding", &error);
                Ok(Row {
                    name: row.try_get_by_index::<String>(0).map_err(decode)?,
                    payload: row.try_get_by_index::<String>(1).map_err(decode)?,
                    version: row.try_get_by_index::<i64>(2).map_err(decode)?,
                })
            })
            .collect()
    }

    /// 开了审计时同一事务里写一条 `audit::record`，只记组名、新版本与改动的字段名，不记取值。
    pub(crate) async fn save(
        &self,
        name: &str,
        payload: String,
        expected: i64,
        changed: Vec<String>,
    ) -> Result<i64, SettingsError> {
        if !self.audited {
            return self.write(&*self.db, name, payload, expected).await;
        }
        let transaction = self
            .db
            .begin()
            .await
            .map_err(failed("settings transaction"))?;
        let version = self.write(&transaction, name, payload, expected).await?;
        let detail = json!({"group": name, "version": version, "fields": changed});
        audit::record(&transaction, SETTINGS_TABLE, "save", detail)
            .await
            .map_err(|error| SettingsError::write("settings audit record", &error))?;
        transaction
            .commit()
            .await
            .map_err(|error| SettingsError::write("settings commit", &error))?;
        Ok(version)
    }

    /// 版本 0 表示还没有这一行，按插入写，与并发的首次写入撞主键时是冲突；其余版本只改写版本相同的那一行。
    async fn write(
        &self,
        db: &impl ConnectionTrait,
        name: &str,
        payload: String,
        expected: i64,
    ) -> Result<i64, SettingsError> {
        let conflict = || SettingsError::VersionConflict(name.to_owned());
        let now = now_ms();
        if expected == 0 {
            let insert = format!("INSERT INTO {SETTINGS_TABLE} (name, payload, version, updated_at) VALUES (?, ?, 1, ?)");
            let values = vec![name.into(), payload.into(), now.into()];
            return match db.execute_raw(self.statement(&insert, values)).await {
                Ok(_) => Ok(1),
                Err(error)
                    if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) =>
                {
                    Err(conflict())
                }
                Err(error) => Err(SettingsError::write("settings insert", &error)),
            };
        }
        let next = expected.checked_add(1).ok_or_else(conflict)?;
        let update = format!("UPDATE {SETTINGS_TABLE} SET payload = ?, version = ?, updated_at = ? WHERE name = ? AND version = ?");
        let values = vec![
            payload.into(),
            next.into(),
            now.into(),
            name.into(),
            expected.into(),
        ];
        let updated = db
            .execute_raw(self.statement(&update, values))
            .await
            .map_err(|error| SettingsError::write("settings update", &error))?;
        match updated.rows_affected() {
            0 => Err(conflict()),
            _ => Ok(next),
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

fn failed(operation: &'static str) -> impl Fn(DbErr) -> SettingsError {
    move |error| SettingsError::database(operation, &error)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}
