//! `FlyIdentityService` 的 SeaORM SQL 事务扩展：表名映射、迁移生成与事务内连带删号。

use super::FlyIdentityService;
#[cfg(feature = "seaorm-migration")]
use crate::identity::store::sql::IdentitySchemaOptions;
use crate::identity::{
    IdentityBackendKind, IdentityConfig, IdentityHandle, IdentityService, IdentityTables,
    ReRegistrationPolicy, SqlIdentityStore, TenancyService,
};
use crate::livecell::fly::FlyAccountConfig;
use crate::seaorm::sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbErr, SqlErr, Statement,
    TransactionTrait, Value,
};
use kxed_core::crypto::AppKeyRing;
use kxed_core::database::{same_table, table_identity};
use kxed_core::plugin::PluginError;
use kxed_livecell::fly::account::{AccountError, MIN_PASSWORD_CHARS};
use kxed_livecell::fly::seaorm::AccountTables;
use std::sync::{Arc, OnceLock};

pub(super) struct SqlIdentityCtx {
    pub(super) db: DatabaseConnection,
    pub(super) tables: IdentityTables,
    pub(super) table_id: OnceLock<Option<String>>,
}

/// 将 Fly [`AccountTables`] 映射至统一四表身份内核的 [`IdentityTables`]。
pub fn identity_tables_from(tables: &AccountTables) -> Result<IdentityTables, PluginError> {
    IdentityTables::with_prefix(&tables.table_prefix())
        .map_err(|err| PluginError::config(err.to_string()))
}

/// 为 Fly 账户构造统一四表身份配置（开启多租户扩展表、对齐 `totp_issuer` 与密码最短长度）。
pub fn fly_identity_config(
    tables: &AccountTables,
    config: &FlyAccountConfig,
    signup_open: bool,
) -> Result<IdentityConfig, PluginError> {
    let id_tables = identity_tables_from(tables)?;
    let mut cfg = IdentityConfig {
        backend: IdentityBackendKind::Sql,
        table_prefix: id_tables.prefix,
        enable_auth_events_table: false,
        enable_merges_table: false,
        enable_tenancy_tables: true,
        ..IdentityConfig::default()
    };
    cfg.policy.self_registration_enabled = true;
    cfg.policy.protected_manager_roles = Vec::new();
    let _ = signup_open;
    cfg.policy.credentials.totp.issuer = config.totp_issuer.clone();
    cfg.policy.credentials.password.min_length = config
        .min_password_chars
        .unwrap_or(MIN_PASSWORD_CHARS)
        .max(1);
    cfg.policy.erasure.default_re_registration =
        ReRegistrationPolicy::AllowNewAccount { cooldown_days: 0 };
    Ok(cfg)
}

/// 返回 Fly 统一四表身份内核（含租户与成员扩展表）的 SeaORM 迁移条目。
#[cfg(feature = "seaorm-migration")]
pub fn identity_migrations_for(
    tables: &AccountTables,
) -> Vec<Box<dyn sea_orm_migration::MigrationTrait>> {
    let id_tables =
        identity_tables_from(tables).expect("validated AccountTables yields valid IdentityTables");
    let opts = IdentitySchemaOptions {
        enable_auth_events_table: false,
        enable_merges_table: false,
        enable_tenancy_tables: true,
        auth_events_tidb_ttl_days: None,
    };
    crate::identity::store::sql::identity_migrations(id_tables, opts)
}

impl FlyIdentityService {
    /// 绑定 SQL 连接与身份表名，并缓存表身份以支撑 `delete_user_within` 同库核对。
    pub(crate) async fn with_sql_context(
        mut self,
        db: DatabaseConnection,
        tables: IdentityTables,
    ) -> Result<Self, AccountError> {
        let id = table_identity(&db, &tables.users)
            .await
            .map_err(|_| AccountError::Unavailable)?;
        let cell = OnceLock::new();
        let _ = cell.set(id);
        self.sql = Some(Arc::new(SqlIdentityCtx {
            db,
            tables,
            table_id: cell,
        }));
        Ok(self)
    }

    /// 独立构造 SQL 四表身份驱动的 Fly 账户服务（供测试与独立 seeder 复用）。
    pub async fn for_seaorm(
        db: DatabaseConnection,
        keyring: AppKeyRing,
        issuer: impl Into<String>,
        tables: AccountTables,
    ) -> Result<Self, AccountError> {
        let id_tables = identity_tables_from(&tables).map_err(|_| AccountError::Unavailable)?;
        let mut cfg = IdentityConfig {
            backend: IdentityBackendKind::Sql,
            table_prefix: id_tables.prefix.clone(),
            enable_auth_events_table: false,
            enable_merges_table: false,
            enable_tenancy_tables: true,
            ..IdentityConfig::default()
        };
        cfg.policy.credentials.totp.issuer = issuer.into();
        cfg.policy.credentials.password.min_length = MIN_PASSWORD_CHARS;
        cfg.policy.self_registration_enabled = true;
        cfg.policy.protected_manager_roles = Vec::new();
        cfg.policy.erasure.default_re_registration =
            ReRegistrationPolicy::AllowNewAccount { cooldown_days: 0 };
        let store = Arc::new(SqlIdentityStore::new(db.clone(), id_tables.clone()));
        let service =
            IdentityService::new(store, cfg, keyring).map_err(|_| AccountError::Unavailable)?;
        let handle = IdentityHandle::new(service);
        let tenancy = TenancyService::new(handle.clone());
        let realm = handle.config().default_realm.clone();
        Self::new(handle, realm, Some(tenancy))
            .with_sql_context(db, id_tables)
            .await
    }

    /// 在应用自己的事务里连带删除账户（含同库核对与外键引用拦截），与业务行一起提交或回滚。
    pub async fn delete_user_within(
        &self,
        txn: &DatabaseTransaction,
        user: i64,
    ) -> Result<(), AccountError> {
        let Some(ref sql) = self.sql else {
            return Err(AccountError::WrongDatabase);
        };
        let expected = sql.table_id.get().and_then(Option::as_deref);
        let matched = same_table(txn, &sql.tables.users, expected)
            .await
            .map_err(|_| AccountError::Unavailable)?;
        if !matched {
            return Err(AccountError::WrongDatabase);
        }
        delete_user_rows_in_tx(txn, &sql.tables, &self.realm_id, user).await
    }

    pub(super) async fn delete_user_sql(&self, user: i64) -> Result<(), AccountError> {
        let Some(ref sql) = self.sql else {
            return Err(AccountError::Unavailable);
        };
        let txn = sql
            .db
            .begin()
            .await
            .map_err(|_| AccountError::Unavailable)?;
        delete_user_rows_in_tx(&txn, &sql.tables, &self.realm_id, user).await?;
        txn.commit().await.map_err(|_| AccountError::Unavailable)
    }
}

async fn delete_user_rows_in_tx(
    txn: &DatabaseTransaction,
    tables: &IdentityTables,
    realm_id: &str,
    user_id: i64,
) -> Result<(), AccountError> {
    let backend = txn.get_database_backend();
    let check_sql = format!(
        "SELECT id FROM {} WHERE id = ? AND realm_id = ? AND deleted_at IS NULL",
        tables.users
    );
    let check_stmt = Statement::from_sql_and_values(
        backend,
        translate_placeholders(backend, &check_sql),
        vec![Value::from(user_id), Value::from(realm_id)],
    );
    let exists = txn
        .query_one_raw(check_stmt)
        .await
        .map_err(|_| AccountError::Unavailable)?
        .is_some();
    if !exists {
        return Err(AccountError::NotFound);
    }

    // 先尝试删除主用户行以捕获业务表外键引用（SQLite/PG/MySQL 均在主行触发 FK 违例）。
    let del_user_sql = format!("DELETE FROM {} WHERE id = ?", tables.users);
    let del_user_stmt = Statement::from_sql_and_values(
        backend,
        translate_placeholders(backend, &del_user_sql),
        vec![Value::from(user_id)],
    );
    txn.execute_raw(del_user_stmt)
        .await
        .map_err(map_delete_err)?;

    for (table, col) in [
        (&tables.memberships, "user_id"),
        (&tables.user_sessions, "user_id"),
        (&tables.user_credentials, "user_id"),
        (&tables.user_identities, "user_id"),
    ] {
        let del_sql = format!("DELETE FROM {table} WHERE {col} = ?");
        let stmt = Statement::from_sql_and_values(
            backend,
            translate_placeholders(backend, &del_sql),
            vec![Value::from(user_id)],
        );
        let _ = txn.execute_raw(stmt).await;
    }
    Ok(())
}

fn map_delete_err(error: DbErr) -> AccountError {
    if matches!(
        error.sql_err(),
        Some(SqlErr::ForeignKeyConstraintViolation(_))
    ) {
        return AccountError::Referenced;
    }
    AccountError::Unavailable
}

fn translate_placeholders(backend: sea_orm::DbBackend, sql: &str) -> String {
    if backend != sea_orm::DbBackend::Postgres {
        return sql.to_owned();
    }
    let mut out = String::with_capacity(sql.len() + 8);
    let mut idx = 0usize;
    for ch in sql.chars() {
        if ch == '?' {
            idx += 1;
            out.push('$');
            out.push_str(&idx.to_string());
        } else {
            out.push(ch);
        }
    }
    out
}
