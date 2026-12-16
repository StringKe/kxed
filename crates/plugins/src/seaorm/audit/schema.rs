use super::stamp::now;
use super::DateTimeUtc;
use crate::seaorm::AsConnection;
use kxed_core::audit::{
    actor_id_type, actor_id_zero, now_expr, timestamp_type, ActorIdKind, SqlDialect, AUDIT_COLUMNS,
    MAX_ACTOR_TYPE_BYTES,
};
use sea_orm::sea_query::{ColumnDef, Expr, Table};
use sea_orm::{ConnectionTrait, DbErr, TransactionSession, TransactionTrait};

/// 九个审计列的 `sea_query::ColumnDef`，类型与默认值同框架内部表的 `audit_column_definitions`；`Schema::create_table_from_entity` 推断的时刻与 uuid 列类型与之不同，审计实体建表用这里的定义。
/// `dialect` 取自 `crate::seaorm::dialect`，MySQL 协议连接要靠它区分 TiDB。
pub fn columns(dialect: SqlDialect, kind: ActorIdKind) -> [ColumnDef; 9] {
    columns_with_comments(dialect, kind, |_| Option::<&str>::None)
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
    columns_with_comments(dialect, kind, default_audit_column_comment)
}

/// 与 [`columns`] 相同，允许调用方通过回调按列名提供注释；MySQL/TiDB 写入列 `COMMENT`，SQLite/PostgreSQL 安全忽略。
pub fn columns_with_comments<F, S>(
    dialect: SqlDialect,
    kind: ActorIdKind,
    mut comment_for: F,
) -> [ColumnDef; 9]
where
    F: FnMut(&'static str) -> Option<S>,
    S: AsRef<str>,
{
    let mut cols = definitions(dialect, kind, |column, fill| {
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

async fn backfill(
    db: &(impl ConnectionTrait + TransactionTrait),
    table: &str,
    kind: ActorIdKind,
    at: DateTimeUtc,
) -> Result<(), DbErr> {
    let dialect = crate::seaorm::connection::dialect::detect(db).await?;
    let columns = match dialect {
        SqlDialect::Postgres => columns(dialect, kind),
        SqlDialect::MySql | SqlDialect::TiDb | SqlDialect::Sqlite => {
            let migrated = migrated_at(dialect, at);
            definitions(dialect, kind, |column, fill| {
                let literal = match fill {
                    Fill::Now => migrated.as_str(),
                    Fill::Zero => actor_id_zero(dialect, kind),
                    Fill::Blank => "''",
                };
                column.extra(format!("DEFAULT {literal}"));
            })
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

enum Fill {
    Now,
    Zero,
    Blank,
}

fn definitions(
    dialect: SqlDialect,
    kind: ActorIdKind,
    mut default: impl FnMut(&mut ColumnDef, Fill),
) -> [ColumnDef; 9] {
    let time = timestamp_type(dialect);
    let id = actor_id_type(dialect, kind);
    let actor_type = format!("VARCHAR({MAX_ACTOR_TYPE_BYTES})");
    let actor_type = actor_type.as_str();
    let [created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type, deleted_at, deleted_by_id, deleted_by_type] =
        AUDIT_COLUMNS;
    [
        (created_at, time, Some(Fill::Now)),
        (created_by_id, &id, Some(Fill::Zero)),
        (created_by_type, actor_type, Some(Fill::Blank)),
        (updated_at, time, Some(Fill::Now)),
        (updated_by_id, &id, Some(Fill::Zero)),
        (updated_by_type, actor_type, Some(Fill::Blank)),
        (deleted_at, time, None),
        (deleted_by_id, &id, None),
        (deleted_by_type, actor_type, None),
    ]
    .map(|(name, column_type, fill)| {
        let mut column = ColumnDef::new(name);
        column.custom(column_type.to_owned());
        match fill {
            Some(fill) => default(column.not_null(), fill),
            None => {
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

#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests {
    use super::super::stamp::from_micros;
    use super::*;
    use sea_orm::sea_query::{ExprTrait, Query};
    use sea_orm::{Database, Value};

    /// 毫秒对齐、整秒与普通微秒三种迁移时刻：按同一时刻绑定参数，等值命中存量行，keyset 游标不把它判为更大。
    #[tokio::test]
    async fn sqlite_backfill_matches_the_bound_timestamp_encoding() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        for micros in [
            1_700_000_000_123_000_i64,
            1_700_000_000_000_000,
            1_700_000_000_123_456,
        ] {
            let at = from_micros(micros);
            let table = format!("existing_{micros}");
            let create = Table::create()
                .table(table.clone())
                .col(ColumnDef::new("id").big_integer().not_null().primary_key())
                .to_owned();
            db.execute(&create).await.unwrap();
            let insert = Query::insert()
                .into_table(table.clone())
                .columns(["id"])
                .values_panic([1_i64.into()])
                .to_owned();
            db.execute(&insert).await.unwrap();

            backfill(&db, &table, ActorIdKind::BigInt, at)
                .await
                .unwrap();

            let matching = |condition: Expr| {
                Query::select()
                    .column("id")
                    .from(table.clone())
                    .and_where(condition)
                    .to_owned()
            };
            let equal = matching(Expr::col("created_at").eq(Value::from(at)));
            assert_eq!(db.query_all(&equal).await.unwrap().len(), 1, "{at}");
            let after = matching(Expr::col("updated_at").gt(Value::from(at)));
            assert!(db.query_all(&after).await.unwrap().is_empty(), "{at}");
        }
    }

    /// 默认值表达式里的 `'now'` 换成固定时刻，整秒、毫秒对齐与普通毫秒三种默认值都按绑定编码等值命中，keyset 不判为更大。
    #[tokio::test]
    async fn sqlite_whole_second_default_matches_the_bound_timestamp_encoding() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        let expression = now_expr(SqlDialect::Sqlite);
        for (index, (instant, micros)) in [
            ("2023-11-14 22:13:20", 1_700_000_000_000_000_i64),
            ("2023-11-14 22:13:20.120", 1_700_000_000_120_000),
            ("2023-11-14 22:13:20.123", 1_700_000_000_123_000),
        ]
        .into_iter()
        .enumerate()
        {
            let fixed = expression.replace("'now'", &format!("'{instant}'"));
            assert_ne!(fixed, expression, "SQLite now expression must read 'now'");
            let table = format!("defaults_{index}");
            let create = Table::create()
                .table(table.clone())
                .col(ColumnDef::new("id").big_integer().not_null().primary_key())
                .col(
                    ColumnDef::new("created_at")
                        .custom(timestamp_type(SqlDialect::Sqlite).to_owned())
                        .not_null()
                        .default(Expr::cust(fixed)),
                )
                .to_owned();
            db.execute(&create).await.unwrap();
            let insert = Query::insert()
                .into_table(table.clone())
                .columns(["id"])
                .values_panic([1_i64.into()])
                .to_owned();
            db.execute(&insert).await.unwrap();
            let read = Query::select()
                .column("created_at")
                .from(table.clone())
                .to_owned();
            let row = db.query_one(&read).await.unwrap().unwrap();
            let at: DateTimeUtc = row.try_get("", "created_at").unwrap();
            assert_eq!(at, from_micros(micros));
            let matching = |condition: Expr| {
                Query::select()
                    .column("id")
                    .from(table.clone())
                    .and_where(condition)
                    .to_owned()
            };
            let equal = matching(Expr::col("created_at").eq(Value::from(at)));
            assert_eq!(db.query_all(&equal).await.unwrap().len(), 1, "{at}");
            let after = matching(Expr::col("created_at").gt(Value::from(at)));
            assert!(db.query_all(&after).await.unwrap().is_empty(), "{at}");
        }
    }
}
