//! 存量旧 Fly 5 表拆迁器：自动探测、`dry_run` 预检与受锁事务拆迁编排。

use super::catalog::{count_rows, is_table_present, map_err, table_columns};
use super::legacy_fly_copy::copy_snapshot_in_tx;
use super::legacy_fly_ddl::{backup_table_name, ensure_user_profiles_table, rename_table};
use super::legacy_fly_read::{
    LegacyFlySnapshot, read_legacy_memberships, read_legacy_recovery_codes, read_legacy_tenants,
    read_legacy_users,
};
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::config::IdentityRule;
use crate::identity::error::IdentityError;
use crate::identity::store::IdentityTables;
use crate::identity::store::sql::{IdentitySchemaOptions, SqlIdentityStore, create_statements};
use crate::seaorm::sql::execute_statements;
use crate::seaorm::{SqlDialect, dialect, lock_for_ddl_named};
use kxed_core::database::prefixed_table_name;
use sea_orm::{DatabaseConnection, SqliteTransactionMode, TransactionOptions, TransactionTrait};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// 旧 Fly 账户 5 表及目标档案表名集合。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacyFlyTables {
    pub target: IdentityTables,
    pub login_limits: String,
    pub recovery_codes: String,
    pub user_profiles: String,
}

impl LegacyFlyTables {
    /// 按统一前缀构造旧 Fly 5 表与目标统一身份表名集合。
    pub fn with_prefix(prefix: &str) -> Result<Self, IdentityError> {
        let target = IdentityTables::with_prefix(prefix)?;
        let mk = |suffix: &str| {
            prefixed_table_name(&target.prefix, suffix)
                .map_err(|err| IdentityError::Configuration(err.to_string()))
        };
        Ok(Self {
            login_limits: mk("login_limits")?,
            recovery_codes: mk("recovery_codes")?,
            user_profiles: mk("user_profiles")?,
            target,
        })
    }
}

#[derive(Clone, Debug)]
pub struct LegacyFlyMigrateOptions {
    pub realm_id: String,
    pub scope_key: String,
    pub dry_run: bool,
    pub actor: AuditActorStamp,
}

impl Default for LegacyFlyMigrateOptions {
    fn default() -> Self {
        let realm_id = "default".to_owned();
        Self {
            scope_key: IdentityRule::username_default()
                .scope
                .resolve(&realm_id, None),
            realm_id,
            dry_run: false,
            actor: AuditActorStamp::system(),
        }
    }
}

/// 旧 Fly 5 表结构探测结果。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyFlyProbe {
    pub is_legacy_fly: bool,
    pub is_already_migrated: bool,
    pub has_legacy_tenants: bool,
    pub has_legacy_memberships: bool,
    pub has_recovery_codes: bool,
}

/// 旧 Fly 迁移报告（同时用于 `dry_run` 预检与正式执行结果）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyFlyReport {
    pub detected_legacy: bool,
    pub already_migrated: bool,
    pub dry_run: bool,
    pub users_migrated: u64,
    pub identities_migrated: u64,
    pub passwords_migrated: u64,
    pub totp_active_migrated: u64,
    pub totp_pending_migrated: u64,
    pub recovery_codes_migrated: u64,
    pub profiles_migrated: u64,
    pub tenants_migrated: u64,
    pub memberships_migrated: u64,
}

/// 自动探测目标库是否为存量旧 Fly 5 表结构（`<p>_users` 含 `username`/`password_hash` 且缺 `realm_id`）。
pub async fn detect_legacy_fly(
    db: &DatabaseConnection,
    tables: &LegacyFlyTables,
) -> Result<LegacyFlyProbe, IdentityError> {
    let sql_dialect = dialect(db).await.map_err(map_err)?;
    let user_cols = table_columns(db, sql_dialect, &tables.target.users).await?;
    let is_legacy_fly = is_legacy_users(&user_cols);
    let is_already_migrated =
        user_cols.contains("realm_id") && !user_cols.contains("password_hash");
    let tenant_cols = table_columns(db, sql_dialect, &tables.target.tenants).await?;
    let has_legacy_tenants = tenant_cols.contains("id")
        && tenant_cols.contains("name")
        && !tenant_cols.contains("realm_id");
    let member_cols = table_columns(db, sql_dialect, &tables.target.memberships).await?;
    let has_legacy_memberships = member_cols.contains("user_id")
        && member_cols.contains("tenant_id")
        && !member_cols.contains("active_membership_key");
    let rc_cols = table_columns(db, sql_dialect, &tables.recovery_codes).await?;
    let has_recovery_codes = rc_cols.contains("salt") && rc_cols.contains("code_hash");
    Ok(LegacyFlyProbe {
        is_legacy_fly,
        is_already_migrated,
        has_legacy_tenants,
        has_legacy_memberships,
        has_recovery_codes,
    })
}

fn is_legacy_users(cols: &HashSet<String>) -> bool {
    cols.contains("username") && cols.contains("password_hash") && !cols.contains("realm_id")
}

/// MySQL / TiDB 改名与建表不在事务里：备份有账户而新表缺失或一个都没收到，就是中途失败的现场。
async fn ensure_not_half_migrated(
    db: &DatabaseConnection,
    users: &str,
) -> Result<(), IdentityError> {
    let sql_dialect = dialect(db).await.map_err(map_err)?;
    let backup = backup_table_name(users)?;
    if !is_legacy_users(&table_columns(db, sql_dialect, &backup).await?)
        || count_rows(db, &backup).await? == 0
    {
        return Ok(());
    }
    if is_table_present(db, sql_dialect, users).await? {
        let copied =
            format!("(SELECT id FROM {users} WHERE id IN (SELECT id FROM {backup})) AS copied");
        if count_rows(db, &copied).await? > 0 {
            return Ok(());
        }
    }
    Err(IdentityError::Configuration(format!(
        "legacy Fly migration stopped half way: accounts in {backup} are missing from {users}; \
         drop the new tables, rename the *_legacy_fly_bak tables back and run again"
    )))
}

/// 执行存量旧 Fly 5 表到统一身份内核的拆迁（支持 `dry_run` 预检，重复执行幂等跳过）。
pub async fn migrate_legacy_fly(
    db: &DatabaseConnection,
    tables: &LegacyFlyTables,
    opts: &LegacyFlyMigrateOptions,
) -> Result<LegacyFlyReport, IdentityError> {
    tables.target.validate()?;
    let probe = detect_legacy_fly(db, tables).await?;
    if !probe.is_legacy_fly {
        ensure_not_half_migrated(db, &tables.target.users).await?;
        return Ok(LegacyFlyReport {
            detected_legacy: false,
            already_migrated: probe.is_already_migrated,
            dry_run: opts.dry_run,
            ..Default::default()
        });
    }
    let snap = LegacyFlySnapshot {
        users: read_legacy_users(db, &tables.target.users).await?,
        tenants: if probe.has_legacy_tenants {
            read_legacy_tenants(db, &tables.target.tenants).await?
        } else {
            Vec::new()
        },
        memberships: if probe.has_legacy_memberships {
            read_legacy_memberships(db, &tables.target.memberships).await?
        } else {
            Vec::new()
        },
        recovery_codes: if probe.has_recovery_codes {
            read_legacy_recovery_codes(db, &tables.recovery_codes).await?
        } else {
            Vec::new()
        },
    };
    let report = LegacyFlyReport {
        detected_legacy: true,
        already_migrated: false,
        dry_run: opts.dry_run,
        users_migrated: snap.users.len() as u64,
        identities_migrated: snap.users.len() as u64,
        passwords_migrated: snap.users.len() as u64,
        totp_active_migrated: snap
            .users
            .iter()
            .filter(|u| u.totp_secret.is_some())
            .count() as u64,
        totp_pending_migrated: snap
            .users
            .iter()
            .filter(|u| u.totp_pending.is_some())
            .count() as u64,
        recovery_codes_migrated: if probe.has_recovery_codes {
            count_rows(db, &tables.recovery_codes).await?
        } else {
            0
        },
        profiles_migrated: snap.users.len() as u64,
        tenants_migrated: snap.tenants.len() as u64,
        memberships_migrated: snap.memberships.len() as u64,
    };
    if opts.dry_run {
        return Ok(report);
    }

    let sql_dialect = dialect(db).await.map_err(map_err)?;
    let users_bak = backup_table_name(&tables.target.users)?;
    let tenants_bak = backup_table_name(&tables.target.tenants)?;
    let members_bak = backup_table_name(&tables.target.memberships)?;
    let schema_opts = IdentitySchemaOptions {
        enable_auth_events_table: true,
        enable_merges_table: false,
        enable_tenancy_tables: true,
        auth_events_tidb_ttl_days: None,
    };
    let store = SqlIdentityStore::new(db.clone(), tables.target.clone());
    let now = UtcTimestamp::now();

    if matches!(sql_dialect, SqlDialect::Postgres | SqlDialect::Sqlite) {
        let tx_opts = TransactionOptions {
            sqlite_transaction_mode: (sql_dialect == SqlDialect::Sqlite)
                .then_some(SqliteTransactionMode::Immediate),
            ..Default::default()
        };
        let tx = db.begin_with_options(tx_opts).await.map_err(map_err)?;
        if sql_dialect == SqlDialect::Postgres {
            let lock_key = format!("identity_legacy_fly:{}", tables.target.prefix);
            lock_for_ddl_named(&tx, &lock_key).await.map_err(map_err)?;
        }
        rename_table(&tx, &tables.target.users, &users_bak).await?;
        if probe.has_legacy_tenants {
            rename_table(&tx, &tables.target.tenants, &tenants_bak).await?;
        }
        if probe.has_legacy_memberships {
            rename_table(&tx, &tables.target.memberships, &members_bak).await?;
        }
        let stmts = create_statements(sql_dialect, &tables.target, &schema_opts);
        execute_statements(&tx, &stmts).await.map_err(map_err)?;
        ensure_user_profiles_table(&tx, sql_dialect, &tables.user_profiles).await?;
        copy_snapshot_in_tx(&store, &tx, tables, opts, now, &snap).await?;
        tx.commit().await.map_err(map_err)?;
    } else {
        rename_table(db, &tables.target.users, &users_bak).await?;
        if probe.has_legacy_tenants {
            rename_table(db, &tables.target.tenants, &tenants_bak).await?;
        }
        if probe.has_legacy_memberships {
            rename_table(db, &tables.target.memberships, &members_bak).await?;
        }
        store.ensure_schema(&schema_opts).await?;
        ensure_user_profiles_table(db, sql_dialect, &tables.user_profiles).await?;
        let tx = db.begin().await.map_err(map_err)?;
        copy_snapshot_in_tx(&store, &tx, tables, opts, now, &snap).await?;
        tx.commit().await.map_err(map_err)?;
    }
    Ok(report)
}
