use super::comments::{ensure_comments, RECORDS_TABLE_COMMENT, SUBJECTS_TABLE_COMMENT};
use super::{begin_detached, dialect, unavailable, AuthError, AuthTables};
use crate::auth::UnavailableCause;
use crate::seaorm::lock_for_ddl_named;
use crate::seaorm::sql::comments::{column_comment, table_comment};
use crate::seaorm::sql::indexes::{self, Index};
use kxed_core::audit::{audit_column_definitions, ActorIdKind, SqlDialect, AUDIT_COLUMNS};
use kxed_core::database::ErrorCause;
use sea_orm::{ConnectionTrait, DatabaseConnection, TransactionOptions};
use std::fmt;

const SUBJECT_COLUMNS: [&str; 2] = ["namespace", "account"];
const RECORD_COLUMNS: [&str; 9] = [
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

/// 已存在的表缺本版本的列。`CREATE TABLE IF NOT EXISTS` 对它不起作用，放行会让之后每条查询都失败成 503。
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

/// 结构完整时只读目录，不执行 DDL；缺结构时 PostgreSQL 在带 `lock_timeout` 的事务里建，遇写事务持锁时失败而不是排队。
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
        create(&transaction, dialect, kind, tables).await?;
        Ok(transaction.commit().await.map_err(unavailable)?)
    } else {
        create(database, dialect, kind, tables).await?;
        ensure_comments(database, kind, tables).await?;
        Ok(())
    }
}

fn columns(is_subjects: bool) -> impl Iterator<Item = &'static str> {
    let own: &[&'static str] = if is_subjects {
        &SUBJECT_COLUMNS
    } else {
        &RECORD_COLUMNS
    };
    own.iter().chain(AUDIT_COLUMNS.iter()).copied()
}

fn probes(tables: &AuthTables) -> [String; 2] {
    [
        (tables.subjects.as_str(), true),
        (tables.records.as_str(), false),
    ]
    .map(|(table, is_subjects)| {
        let columns = columns(is_subjects).collect::<Vec<_>>().join(", ");
        format!("SELECT {columns} FROM {table} WHERE 1 = 0")
    })
}

/// 逐列只读探测已存在的表；连接或瞬时错误按不可用返回，不误报成结构不符。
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
        for column in columns(is_subjects) {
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

async fn selects(database: &DatabaseConnection, sql: &str) -> Result<bool, AuthError> {
    match database.execute_unprepared(sql).await {
        Ok(_) => Ok(true),
        Err(error) => {
            let cause = ErrorCause::of(&error);
            if cause.connection || cause.transient {
                Err(unavailable(error))
            } else {
                Ok(false)
            }
        }
    }
}

pub(super) fn specs(tables: &AuthTables) -> [Index<'_>; 2] {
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
    ]
}

async fn create(
    database: &impl ConnectionTrait,
    dialect: SqlDialect,
    kind: ActorIdKind,
    tables: &AuthTables,
) -> Result<(), AuthError> {
    let mysql = dialect.is_mysql_family();
    let audit = audit_column_definitions(dialect, kind);
    let options = dialect.table_options();
    let subjects = &tables.subjects;
    let records = &tables.records;
    let indexes = specs(tables);
    database
        .execute_unprepared(&format!(
            "CREATE TABLE IF NOT EXISTS {subjects} (
    namespace VARCHAR(64) NOT NULL{c_namespace}, account VARCHAR(64) NOT NULL{c_account},
    {audit},
    PRIMARY KEY (namespace, account)
){options}{t_subjects}",
            c_namespace = column_comment(dialect, "账户所属命名空间"),
            c_account = column_comment(dialect, "登录账号名"),
            t_subjects = table_comment(dialect, SUBJECTS_TABLE_COMMENT)
        ))
        .await
        .map_err(unavailable)?;
    let inline: String = indexes
        .iter()
        .filter(|_| mysql)
        .map(Index::inline)
        .collect();
    database
        .execute_unprepared(&format!(
            "CREATE TABLE IF NOT EXISTS {records} (
    namespace VARCHAR(64) NOT NULL{c_namespace}, id VARCHAR(32) NOT NULL{c_id}, account VARCHAR(64) NOT NULL{c_account},
    device VARCHAR(128) NOT NULL{c_device}, expires_at BIGINT NOT NULL{c_expires}, idle_secs BIGINT NOT NULL{c_idle},
    last_seen_at BIGINT NOT NULL{c_last_seen}, cookie_id VARCHAR(256) NULL{c_cookie}, body TEXT NOT NULL{c_body},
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
        ))
        .await
        .map_err(unavailable)?;
    indexes::ensure(database, &indexes)
        .await
        .map_err(unavailable)
}
