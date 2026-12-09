//! 设置组存储契约 [`SettingsStore`] 与默认 SeaORM 实现 [`SqlSettingsStore`]。

mod schema;

pub(crate) use schema::create_settings_statement;

use crate::seaorm::audit::history::{record_with, AuditTables};
use crate::seaorm::sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, DbErr, SqlErr, Statement, TransactionTrait,
    Value,
};
use crate::settings::tables::{SettingsTables, DEFAULT_SETTINGS_TABLE};
use crate::settings::SettingsError;
use serde_json::json;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub const SETTINGS_TABLE: &str = DEFAULT_SETTINGS_TABLE;

/// 一组设置序列化后的字节上限，等于 MySQL `TEXT` 列的容量；服务进程每次重读把全部组读进内存。
pub const MAX_SETTINGS_BYTES: usize = 65_535;

/// 组名列的宽度，与 `#[derive(SettingsGroup)]` 的编译期校验相同。
pub(crate) const NAME_BYTES: usize = 64;

/// 持久化层返回的单组设置原始行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsRow {
    pub name: String,
    pub payload: String,
    pub version: i64,
}

/// [`SettingsStore`] 异步方法返回的装箱 Future。
pub type SettingsStoreFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 运行期设置组存储契约。
pub trait SettingsStore: Send + Sync {
    /// 加载全部设置组原始行。
    fn load(&self) -> SettingsStoreFuture<'_, Result<Vec<SettingsRow>, SettingsError>>;

    /// 带乐观版本号保存设置组；`expected == 0` 表示首次写入，返回写入后的新版本号。
    fn save(
        &self,
        name: &str,
        payload: String,
        expected: i64,
        changed: Vec<String>,
    ) -> SettingsStoreFuture<'_, Result<i64, SettingsError>>;
}

/// 基于 SeaORM 连接与可配 [`SettingsTables`] 的默认 [`SettingsStore`] 实现。
#[derive(Clone)]
pub struct SqlSettingsStore {
    db: Arc<DatabaseConnection>,
    tables: SettingsTables,
    audited: bool,
    audit_tables: AuditTables,
}

impl SqlSettingsStore {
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

    /// 缺表或缺列时语句失败，服务进程的启动据此指向迁移。
    async fn load_rows(&self) -> Result<Vec<SettingsRow>, SettingsError> {
        self.tables
            .validate()
            .map_err(|err| SettingsError::Storage(err.to_string()))?;
        let table = &self.tables.settings;
        let sql = format!("SELECT name, payload, version FROM {table} ORDER BY name");
        let rows = self
            .db
            .query_all_raw(Statement::from_string(self.backend(), sql));
        let rows = rows.await.map_err(failed("settings load"))?;
        rows.iter()
            .map(|row| {
                let decode =
                    |error: DbErr| SettingsError::database("settings row decoding", &error);
                Ok(SettingsRow {
                    name: row.try_get_by_index::<String>(0).map_err(decode)?,
                    payload: row.try_get_by_index::<String>(1).map_err(decode)?,
                    version: row.try_get_by_index::<i64>(2).map_err(decode)?,
                })
            })
            .collect()
    }

    /// 开了审计时同一事务里写一条 `audit::record_with`，只记组名、新版本与改动的字段名，不记取值。
    async fn save_row(
        &self,
        name: &str,
        payload: String,
        expected: i64,
        changed: Vec<String>,
    ) -> Result<i64, SettingsError> {
        self.tables
            .validate()
            .map_err(|err| SettingsError::Storage(err.to_string()))?;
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
        record_with(
            &transaction,
            &self.audit_tables,
            &self.tables.settings,
            "save",
            detail,
        )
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
        let table = &self.tables.settings;
        let now = now_ms();
        if expected == 0 {
            let insert = format!(
                "INSERT INTO {table} (name, payload, version, updated_at) VALUES (?, ?, 1, ?)"
            );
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
        let update = format!(
            "UPDATE {table} SET payload = ?, version = ?, updated_at = ? WHERE name = ? AND version = ?"
        );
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
        crate::seaorm::sql::statement(self.backend(), sql, values)
    }
}

impl SettingsStore for SqlSettingsStore {
    fn load(&self) -> SettingsStoreFuture<'_, Result<Vec<SettingsRow>, SettingsError>> {
        Box::pin(async move { self.load_rows().await })
    }

    fn save(
        &self,
        name: &str,
        payload: String,
        expected: i64,
        changed: Vec<String>,
    ) -> SettingsStoreFuture<'_, Result<i64, SettingsError>> {
        let name = name.to_owned();
        Box::pin(async move { self.save_row(&name, payload, expected, changed).await })
    }
}

fn failed(operation: &'static str) -> impl Fn(DbErr) -> SettingsError {
    move |error| SettingsError::database(operation, &error)
}

fn now_ms() -> i64 {
    kxed_utils::time::now_unix_ms_i64()
}
