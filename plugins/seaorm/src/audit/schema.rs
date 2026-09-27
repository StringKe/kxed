use super::stamp::now;
use kxed_core::audit::{
    actor_id_type, actor_id_zero, now_expr, timestamp_type, ActorIdKind, SqlDialect, AUDIT_COLUMNS,
};
use sea_orm::sea_query::{ColumnDef, Expr, Table};
use sea_orm::{ConnectionTrait, DbBackend, DbErr, TransactionSession, TransactionTrait};

/// 九个审计列的 `sea_query::ColumnDef`，类型与默认值同框架内部表的 `audit_column_definitions`；
/// `Schema::create_table_from_entity` 推断的时刻与 uuid 列类型与之不同，审计实体建表用这里的定义。
/// 只支持 PostgreSQL、MySQL 与 SQLite，其他 `DbBackend` 会 panic。
pub fn columns(backend: DbBackend, kind: ActorIdKind) -> [ColumnDef; 9] {
    let dialect = dialect(backend);
    definitions(dialect, kind, |column, fill| {
        column.default(match fill {
            Fill::Now => Expr::cust(now_expr(dialect)),
            Fill::Zero => Expr::cust(actor_id_zero(dialect, kind)),
            Fill::Blank => Expr::val(""),
        });
    })
}

/// 给已有业务表补九个审计列，整体生效或整体失败。SQLite 与 MySQL 的 ADD COLUMN 只接受常量默认值，
/// 时刻列的默认值因此固定为迁移时刻；PostgreSQL 沿用 `columns` 的定义。
pub async fn add_columns(
    db: &(impl ConnectionTrait + TransactionTrait),
    table: &str,
    kind: ActorIdKind,
) -> Result<(), DbErr> {
    let backend = db.get_database_backend();
    let dialect = dialect(backend);
    let columns = match dialect {
        SqlDialect::Postgres => columns(backend, kind),
        SqlDialect::MySql | SqlDialect::Sqlite => {
            let migrated = migrated_at(dialect);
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
                    crate::cause::warn("audit column migration rollback failed", &rollback);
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
    let [created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type, deleted_at, deleted_by_id, deleted_by_type] =
        AUDIT_COLUMNS;
    [
        (created_at, time, Some(Fill::Now)),
        (created_by_id, &id, Some(Fill::Zero)),
        (created_by_type, "VARCHAR(32)", Some(Fill::Blank)),
        (updated_at, time, Some(Fill::Now)),
        (updated_by_id, &id, Some(Fill::Zero)),
        (updated_by_type, "VARCHAR(32)", Some(Fill::Blank)),
        (deleted_at, time, None),
        (deleted_by_id, &id, None),
        (deleted_by_type, "VARCHAR(32)", None),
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

/// 迁移时刻取应用时钟，与审计写入盖章的时钟一致；格式与 SQLx 对 `DateTimeUtc` 的编码一致。
fn migrated_at(dialect: SqlDialect) -> String {
    let format = match dialect {
        SqlDialect::MySql => "%Y-%m-%d %H:%M:%S%.6f",
        SqlDialect::Postgres | SqlDialect::Sqlite => "%Y-%m-%dT%H:%M:%S%.6f+00:00",
    };
    format!("'{}'", now().format(format))
}

fn dialect(backend: DbBackend) -> SqlDialect {
    match backend {
        DbBackend::Postgres => SqlDialect::Postgres,
        DbBackend::MySql => SqlDialect::MySql,
        DbBackend::Sqlite => SqlDialect::Sqlite,
        other => panic!("audit columns support PostgreSQL, MySQL and SQLite, not {other:?}"),
    }
}
