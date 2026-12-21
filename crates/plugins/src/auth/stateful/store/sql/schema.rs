use super::comments::{ensure_comments, RECORDS_TABLE_COMMENT, SUBJECTS_TABLE_COMMENT};
use super::evolve::{evolve_records, evolved_column_specs, selects, EVOLVED_RECORD_COLUMNS};
use super::{begin_detached, dialect, unavailable, AuthError, AuthTables};
use crate::auth::UnavailableCause;
use crate::seaorm::lock_for_ddl_named;
use crate::seaorm::sql::comments::{column_comment, table_comment};
use crate::seaorm::sql::indexes::{self, Index};
use kxed_core::audit::{audit_column_definitions, ActorIdKind, SqlDialect, AUDIT_COLUMNS};
use sea_orm::{ConnectionTrait, DatabaseConnection, TransactionOptions};
use std::fmt;

const SUBJECT_COLUMNS: [&str; 2] = ["namespace", "account"];
/// 存量 `kxed_auth_records` 核心旧列（缺失任一列说明表已损坏，不盲目补列）。
const LEGACY_RECORD_COLUMNS: [&str; 9] = [
    "namespace",
    "id",
    "account",
    "device",
    "expires_at",
    "idle_secs",
    "last_seen_at",
    "cookie_id",
    "body",
];

/// 已存在的表缺核心基础列。`CREATE TABLE IF NOT EXISTS` 对它不起作用，放行会让之后每条查询都失败成 503。
pub(crate) struct SchemaMismatch {
    table: String,
    missing: Vec<&'static str>,
}

impl fmt::Display for SchemaMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "table {} lacks columns {}; stop every process, drop {} and start again so it is recreated",
            self.table,
            self.missing.join(", "),
            self.table
        )
    }
}

pub(crate) enum MigrateError {
    Store(AuthError),
    Mismatch(SchemaMismatch),
}

impl From<AuthError> for MigrateError {
    fn from(error: AuthError) -> Self {
        Self::Store(error)
    }
}

impl fmt::Display for MigrateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(error) => error.fmt(f),
            Self::Mismatch(mismatch) => mismatch.fmt(f),
        }
    }
}

impl MigrateError {
    pub(crate) fn into_auth(self) -> AuthError {
        match self {
            Self::Store(error) => error,
            Self::Mismatch(mismatch) => {
                AuthError::unavailable_detailed(UnavailableCause::StoreCorrupt, mismatch)
            }
        }
    }
}

/// 结构完整时只读目录，不执行 DDL；存量旧表缺少增量演进列时幂等安全补列与补索引，核心旧列缺失才报错。
pub(super) async fn migrate(
    database: &DatabaseConnection,
    kind: ActorIdKind,
    tables: &AuthTables,
) -> Result<(), MigrateError> {
    tables.validate().map_err(|_| AuthError::Invalid)?;
    let probes = probes(tables);
    if indexes::current(database, &probes, &specs(tables))
        .await
        .map_err(unavailable)?
    {
        ensure_comments(database, kind, tables).await?;
        return Ok(());
    }
    if let Some(mismatch) = mismatch(database, tables).await? {
        return Err(MigrateError::Mismatch(mismatch));
    }
    let dialect = dialect(database).await?;
    if dialect == SqlDialect::Postgres {
        let transaction = begin_detached(database, TransactionOptions::default()).await?;
        let lock_name = format!("auth_stateful:{}", tables.records);
        lock_for_ddl_named(&transaction, &lock_name)
            .await
            .map_err(unavailable)?;
        create_and_evolve(&transaction, dialect, kind, tables).await?;
        Ok(transaction.commit().await.map_err(unavailable)?)
    } else {
        create_and_evolve(database, dialect, kind, tables).await?;
        ensure_comments(database, kind, tables).await?;
        Ok(())
    }
}

fn core_columns(is_subjects: bool) -> impl Iterator<Item = &'static str> {
    let own: &[&'static str] = if is_subjects {
        &SUBJECT_COLUMNS
    } else {
        &LEGACY_RECORD_COLUMNS
    };
    own.iter().chain(AUDIT_COLUMNS.iter()).copied()
}

fn all_columns(is_subjects: bool) -> impl Iterator<Item = &'static str> {
    let evolved: &[&'static str] = if is_subjects {
        &[]
    } else {
        &EVOLVED_RECORD_COLUMNS
    };
    core_columns(is_subjects).chain(evolved.iter().copied())
}

fn probes(tables: &AuthTables) -> [String; 2] {
    [
        (tables.subjects.as_str(), true),
        (tables.records.as_str(), false),
    ]
    .map(|(table, is_subjects)| {
        let columns = all_columns(is_subjects).collect::<Vec<_>>().join(", ");
        format!("SELECT {columns} FROM {table} WHERE 1 = 0")
    })
}

/// 逐列只读探测已存在表的核心旧列；仅核心列缺失时视为结构不符，增量列缺失交给幂等补列。
async fn mismatch(
    database: &DatabaseConnection,
    tables: &AuthTables,
) -> Result<Option<SchemaMismatch>, AuthError> {
    for (table, is_subjects) in [
        (tables.subjects.as_str(), true),
        (tables.records.as_str(), false),
    ] {
        if !selects(database, &format!("SELECT 1 FROM {table} WHERE 1 = 0")).await? {
            continue;
        }
        let mut missing = Vec::new();
        for column in core_columns(is_subjects) {
            if !selects(
                database,
                &format!("SELECT {column} FROM {table} WHERE 1 = 0"),
            )
            .await?
            {
                missing.push(column);
            }
        }
        if missing.is_empty() {
            continue;
        }
        return Ok(Some(SchemaMismatch {
            table: table.to_owned(),
            missing,
        }));
    }
    Ok(None)
}

pub(super) fn specs(tables: &AuthTables) -> [Index<'_>; 3] {
    let mut single_device = Index::new(
        &tables.records,
        tables.single_device_index(),
        "active_single_device_key",
    )
    .with_comment("单设备互斥活跃占位键唯一索引，撤销后置 NULL 允许再登录");
    single_device.unique = true;
    [
        Index::new(
            &tables.records,
            tables.account_index(),
            "namespace, account",
        )
        .with_comment("按命名空间与账号查询该账号的全部会话"),
        Index::new(
            &tables.records,
            tables.expiry_index(),
            "namespace, expires_at",
        )
        .with_comment("按命名空间与过期时刻清理过期会话"),
        single_device,
    ]
}

pub(crate) fn create_statements(
    dialect: SqlDialect,
    kind: ActorIdKind,
    tables: &AuthTables,
) -> [String; 2] {
    let mysql = dialect.is_mysql_family();
    let audit = audit_column_definitions(dialect, kind);
    let options = dialect.table_options();
    let subjects = &tables.subjects;
    let records = &tables.records;
    let indexes = specs(tables);
    let evolved_cols: String = evolved_column_specs(dialect)
        .into_iter()
        .map(|(name, def, comment)| format!("{name} {def}{}", column_comment(dialect, comment)))
        .collect::<Vec<_>>()
        .join(",\n    ");
    let inline: String = indexes
        .iter()
        .filter(|_| mysql)
        .map(Index::inline)
        .collect();
    [
        format!(
            "CREATE TABLE IF NOT EXISTS {subjects} (
    namespace VARCHAR(64) NOT NULL{c_namespace}, account VARCHAR(64) NOT NULL{c_account},
    {audit},
    PRIMARY KEY (namespace, account)
){options}{t_subjects}",
            c_namespace = column_comment(dialect, "账户所属命名空间"),
            c_account = column_comment(dialect, "登录账号名"),
            t_subjects = table_comment(dialect, SUBJECTS_TABLE_COMMENT)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {records} (
    namespace VARCHAR(64) NOT NULL{c_namespace}, id VARCHAR(32) NOT NULL{c_id}, account VARCHAR(64) NOT NULL{c_account},
    device VARCHAR(128) NOT NULL{c_device}, expires_at BIGINT NOT NULL{c_expires}, idle_secs BIGINT NOT NULL{c_idle},
    last_seen_at BIGINT NOT NULL{c_last_seen}, cookie_id VARCHAR(256) NULL{c_cookie}, body TEXT NOT NULL{c_body},
    {evolved_cols},
    {audit},
    PRIMARY KEY (namespace, id){inline}
){options}{t_records}",
            c_namespace = column_comment(dialect, "会话所属命名空间"),
            c_id = column_comment(dialect, "会话 ID"),
            c_account = column_comment(dialect, "会话所属登录账号名"),
            c_device = column_comment(dialect, "登录设备标识"),
            c_expires = column_comment(dialect, "会话绝对过期时刻，Unix 秒 UTC"),
            c_idle = column_comment(dialect, "会话空闲超时秒数"),
            c_last_seen = column_comment(dialect, "会话最近活跃时刻，Unix 秒 UTC"),
            c_cookie = column_comment(dialect, "会话 Cookie 标识，NULL 表示未绑定"),
            c_body = column_comment(dialect, "会话业务数据 JSON"),
            t_records = table_comment(dialect, RECORDS_TABLE_COMMENT)
        ),
    ]
}

async fn create_and_evolve(
    database: &impl ConnectionTrait,
    dialect: SqlDialect,
    kind: ActorIdKind,
    tables: &AuthTables,
) -> Result<(), AuthError> {
    for stmt in create_statements(dialect, kind, tables) {
        database
            .execute_unprepared(&stmt)
            .await
            .map_err(unavailable)?;
    }
    evolve_records(database, dialect, tables).await?;
    let indexes = specs(tables);
    indexes::ensure(database, &indexes)
        .await
        .map_err(unavailable)
}
