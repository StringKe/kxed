use super::DateTimeUtc;
use super::stamp::now;
use crate::seaorm::AsConnection;
use kxed_core::audit::{
    AUDIT_COLUMNS, ActorIdKind, MAX_ACTOR_TYPE_BYTES, SqlDialect, actor_id_type, actor_id_zero,
    now_expr, timestamp_type,
};
use sea_orm::sea_query::{ColumnDef, Expr, Table};
use sea_orm::{ConnectionTrait, DbErr, TransactionSession, TransactionTrait};

/// 审计九列的建表选项；默认保持框架标准：非空创建/更新人、`VARCHAR(64)` 操作者类型与方言时间默认值。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuditSchemaOptions {
    nullable_actors: bool,
    actor_type_len: u32,
    timestamp_defaults: bool,
}

impl Default for AuditSchemaOptions {
    fn default() -> Self {
        Self::new()
    }
}

impl AuditSchemaOptions {
    /// 创建默认选项：非空操作者列、`VARCHAR(64)` 操作者类型、时间列附带方言 `DEFAULT`。
    pub const fn new() -> Self {
        Self {
            nullable_actors: false,
            actor_type_len: MAX_ACTOR_TYPE_BYTES as u32,
            timestamp_defaults: true,
        }
    }

    /// 控制创建与更新人列（`created_by_*`、`updated_by_*`）是否允许 `NULL`（默认 `false`）。
    /// 设为 `true` 时改为 `NULL` 且不附带 `DEFAULT 0` / `''`。
    #[must_use]
    pub const fn with_nullable_actors(mut self, nullable: bool) -> Self {
        self.nullable_actors = nullable;
        self
    }

    /// 设置 `*_by_type` 列的 `VARCHAR(n)` 宽度（默认 `64`，合法范围 `1..=255`）。
    #[must_use]
    pub const fn with_actor_type_len(mut self, len: u32) -> Self {
        assert!(
            len >= 1 && len <= 255,
            "audit actor_type_len must be in 1..=255"
        );
        self.actor_type_len = len;
        self
    }

    /// 控制 `created_at` 与 `updated_at` 是否附带 SQL `DEFAULT` 表达式（默认 `true`）。
    /// 设为 `false` 时仅保留 `NOT NULL`，不附带 `DEFAULT`。
    #[must_use]
    pub const fn with_timestamp_defaults(mut self, enabled: bool) -> Self {
        self.timestamp_defaults = enabled;
        self
    }

    /// 创建与更新人列是否允许 `NULL`。
    pub const fn is_nullable_actors(&self) -> bool {
        self.nullable_actors
    }

    /// `*_by_type` 列的 `VARCHAR(n)` 宽度。
    pub const fn actor_type_len(&self) -> u32 {
        self.actor_type_len
    }

    /// `created_at` 与 `updated_at` 是否附带 SQL `DEFAULT` 表达式。
    pub const fn has_timestamp_defaults(&self) -> bool {
        self.timestamp_defaults
    }
}

/// 九个审计列的 `sea_query::ColumnDef`，类型与默认值同框架内部表的 `audit_column_definitions`；`Schema::create_table_from_entity` 推断的时刻与 uuid 列类型与之不同，审计实体建表用这里的定义。
/// `dialect` 取自 `crate::seaorm::dialect`，MySQL 协议连接要靠它区分 TiDB。
pub fn columns(dialect: SqlDialect, kind: ActorIdKind) -> [ColumnDef; 9] {
    columns_with_options(dialect, kind, AuditSchemaOptions::default())
}

/// 与 [`columns`] 相同，允许通过 [`AuditSchemaOptions`] 定制操作者列可空性、`*_by_type` 列宽与时间列默认值。
pub fn columns_with_options(
    dialect: SqlDialect,
    kind: ActorIdKind,
    options: AuditSchemaOptions,
) -> [ColumnDef; 9] {
    columns_with_comments_and_options(dialect, kind, options, |_| Option::<&str>::None)
}

/// 返回标准九个审计列的默认简体中文列注释。
pub fn default_audit_column_comment(column: &str) -> Option<&'static str> {
    match column {
        "created_at" => Some("创建时间"),
        "created_by_id" => Some("创建人 ID"),
        "created_by_type" => Some("创建人类型"),
        "updated_at" => Some("更新时间"),
        "updated_by_id" => Some("更新人 ID"),
        "updated_by_type" => Some("更新人类型"),
        "deleted_at" => Some("软删除时间"),
        "deleted_by_id" => Some("删除人 ID"),
        "deleted_by_type" => Some("删除人类型"),
        _ => None,
    }
}

/// 与 [`columns`] 相同，但在 MySQL/TiDB 方言下为九个审计列附加默认中文列注释，SQLite/PostgreSQL 安全忽略。
pub fn columns_with_default_comments(dialect: SqlDialect, kind: ActorIdKind) -> [ColumnDef; 9] {
    columns_with_default_comments_and_options(dialect, kind, AuditSchemaOptions::default())
}

/// 与 [`columns_with_default_comments`] 相同，同时接受 [`AuditSchemaOptions`] 定制审计列定义。
pub fn columns_with_default_comments_and_options(
    dialect: SqlDialect,
    kind: ActorIdKind,
    options: AuditSchemaOptions,
) -> [ColumnDef; 9] {
    columns_with_comments_and_options(dialect, kind, options, default_audit_column_comment)
}

/// 与 [`columns`] 相同，允许调用方通过回调按列名提供注释；MySQL/TiDB 写入列 `COMMENT`，SQLite/PostgreSQL 安全忽略。
pub fn columns_with_comments<F, S>(
    dialect: SqlDialect,
    kind: ActorIdKind,
    comment_for: F,
) -> [ColumnDef; 9]
where
    F: FnMut(&'static str) -> Option<S>,
    S: AsRef<str>,
{
    columns_with_comments_and_options(dialect, kind, AuditSchemaOptions::default(), comment_for)
}

/// 与 [`columns_with_comments`] 相同，同时接受 [`AuditSchemaOptions`] 定制操作者列可空性、`*_by_type` 列宽与时间列默认值。
pub fn columns_with_comments_and_options<F, S>(
    dialect: SqlDialect,
    kind: ActorIdKind,
    options: AuditSchemaOptions,
    mut comment_for: F,
) -> [ColumnDef; 9]
where
    F: FnMut(&'static str) -> Option<S>,
    S: AsRef<str>,
{
    let mut cols = definitions(dialect, kind, options, |column, fill| {
        // sea-query 给表达式默认值加括号，TiDB 只接受少数函数的括号默认值，时刻与零值都要写成字面形式。
        if dialect == SqlDialect::TiDb {
            let literal = match fill {
                Fill::Now => now_expr(dialect),
                Fill::Zero => actor_id_zero(dialect, kind),
                Fill::Blank => "''",
            };
            column.extra(format!("DEFAULT {literal}"));
            return;
        }
        column.default(match fill {
            Fill::Now => Expr::cust(now_expr(dialect)),
            Fill::Zero => Expr::cust(actor_id_zero(dialect, kind)),
            Fill::Blank => Expr::val(""),
        });
    });
    if dialect.is_mysql_family() {
        for (col, name) in cols.iter_mut().zip(AUDIT_COLUMNS) {
            if let Some(comment) = comment_for(name) {
                let trimmed = comment.as_ref().trim();
                if !trimmed.is_empty() {
                    col.comment(trimmed);
                }
            }
        }
    }
    cols
}

/// 给已有业务表补九个审计列，整体生效或整体失败。SQLite、MySQL 与 TiDB 的 ADD COLUMN 只接受常量默认值，时刻列的默认值因此固定为迁移时刻；PostgreSQL 沿用 `columns` 的定义。
pub async fn add_columns(
    db: &impl AsConnection<Connection: TransactionTrait>,
    table: &str,
    kind: ActorIdKind,
) -> Result<(), DbErr> {
    backfill(db.as_connection(), table, kind, now()).await
}

pub(super) async fn backfill(
    db: &(impl ConnectionTrait + TransactionTrait),
    table: &str,
    kind: ActorIdKind,
    at: DateTimeUtc,
) -> Result<(), DbErr> {
    let dialect = crate::seaorm::connection::dialect::detect(db).await?;
    let columns: Vec<ColumnDef> = match dialect {
        SqlDialect::Postgres => columns(dialect, kind).into_iter().collect(),
        SqlDialect::MySql | SqlDialect::TiDb | SqlDialect::Sqlite => {
            let migrated = migrated_at(dialect, at);
            definitions(
                dialect,
                kind,
                AuditSchemaOptions::default(),
                |column, fill| {
                    let literal = match fill {
                        Fill::Now => migrated.as_str(),
                        Fill::Zero => actor_id_zero(dialect, kind),
                        Fill::Blank => "''",
                    };
                    column.extra(format!("DEFAULT {literal}"));
                },
            )
            .into_iter()
            .collect()
        }
    };
    // SQLite 一条 ALTER 只能加一列，逐列执行时靠事务（调用方已在事务中则是 savepoint）保证不留半迁移的表。
    if dialect == SqlDialect::Sqlite {
        let transaction = db.begin().await?;
        for column in columns {
            let alter = Table::alter()
                .table(table.to_owned())
                .add_column(column)
                .to_owned();
            if let Err(error) = transaction.execute(&alter).await {
                // 写满、IO 错误或 BUSY 时 SQLite 已自行回滚，显式 ROLLBACK 的失败不能盖过首因。
                if let Err(rollback) = transaction.rollback().await {
                    crate::seaorm::connection::cause::warn(
                        "audit column migration rollback failed",
                        &rollback,
                    );
                }
                return Err(error);
            }
        }
        return transaction.commit().await;
    }
    let mut alter = Table::alter();
    alter.table(table.to_owned());
    for column in columns {
        alter.add_column(column);
    }
    db.execute(&alter).await?;
    Ok(())
}

#[derive(Clone, Copy)]
enum Fill {
    Now,
    Zero,
    Blank,
}

#[derive(Clone, Copy)]
enum ColumnNullability {
    NotNull(Option<Fill>),
    Nullable,
}

fn definitions(
    dialect: SqlDialect,
    kind: ActorIdKind,
    options: AuditSchemaOptions,
    mut default: impl FnMut(&mut ColumnDef, Fill),
) -> [ColumnDef; 9] {
    let time = timestamp_type(dialect);
    let id = actor_id_type(dialect, kind);
    let actor_type = format!("VARCHAR({})", options.actor_type_len);
    let actor_type = actor_type.as_str();
    let time_constraint =
        ColumnNullability::NotNull(options.timestamp_defaults.then_some(Fill::Now));
    let actor_id_constraint = if options.nullable_actors {
        ColumnNullability::Nullable
    } else {
        ColumnNullability::NotNull(Some(Fill::Zero))
    };
    let actor_type_constraint = if options.nullable_actors {
        ColumnNullability::Nullable
    } else {
        ColumnNullability::NotNull(Some(Fill::Blank))
    };
    let [
        created_at,
        created_by_id,
        created_by_type,
        updated_at,
        updated_by_id,
        updated_by_type,
        deleted_at,
        deleted_by_id,
        deleted_by_type,
    ] = AUDIT_COLUMNS;
    [
        (created_at, time, time_constraint),
        (created_by_id, &id, actor_id_constraint),
        (created_by_type, actor_type, actor_type_constraint),
        (updated_at, time, time_constraint),
        (updated_by_id, &id, actor_id_constraint),
        (updated_by_type, actor_type, actor_type_constraint),
        (deleted_at, time, ColumnNullability::Nullable),
        (deleted_by_id, &id, ColumnNullability::Nullable),
        (deleted_by_type, actor_type, ColumnNullability::Nullable),
    ]
    .map(|(name, column_type, constraint)| {
        let mut column = ColumnDef::new(name);
        column.custom(column_type.to_owned());
        match constraint {
            ColumnNullability::NotNull(Some(fill)) => default(column.not_null(), fill),
            ColumnNullability::NotNull(None) => {
                column.not_null();
            }
            ColumnNullability::Nullable => {
                column.null();
            }
        }
        column
    })
}

/// 迁移时刻取应用时钟，与审计写入盖章的时钟一致。SQLite 时刻列是按字典序比较的 TEXT，字面量必须与 SQLx 绑定 `OffsetDateTime` 的编码逐字一致，读回值才能用于等值与 keyset 条件。
fn migrated_at(dialect: SqlDialect, at: DateTimeUtc) -> String {
    match dialect {
        SqlDialect::MySql | SqlDialect::TiDb => {
            format!(
                "'{}'",
                at.format(time::macros::format_description!(
                    "[year]-[month]-[day] [hour]:[minute]:[second].[subsecond digits:6]"
                ))
                .unwrap_or_default()
            )
        }
        SqlDialect::Sqlite => format!("'{}'", at.to_rfc3339_auto_si()),
        SqlDialect::Postgres => {
            format!(
                "'{}'",
                at.format(&time::format_description::well_known::Rfc3339)
                    .unwrap_or_default()
            )
        }
    }
}
