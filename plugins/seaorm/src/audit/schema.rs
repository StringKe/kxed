use kxed_core::audit::{
    actor_id_type, actor_id_zero, now_expr, timestamp_type, ActorIdKind, SqlDialect, AUDIT_COLUMNS,
};
use sea_orm::sea_query::{ColumnDef, Expr};
use sea_orm::DbBackend;

/// 九个审计列的 `sea_query::ColumnDef`，类型与默认值同框架内部表的 `audit_column_definitions`；
/// `Schema::create_table_from_entity` 推断的时刻与 uuid 列类型与之不同，审计实体建表用这里的定义。
/// 只支持 PostgreSQL、MySQL 与 SQLite，其他 `DbBackend` 会 panic。
pub fn columns(backend: DbBackend, kind: ActorIdKind) -> [ColumnDef; 9] {
    let dialect = dialect(backend);
    let time = timestamp_type(dialect);
    let id = actor_id_type(dialect, kind);
    let now = || Some(Expr::cust(now_expr(dialect)));
    let zero = || Some(Expr::cust(actor_id_zero(dialect, kind)));
    let blank = || Some(Expr::val(""));
    let [created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type, deleted_at, deleted_by_id, deleted_by_type] =
        AUDIT_COLUMNS;
    [
        column(created_at, time, now()),
        column(created_by_id, &id, zero()),
        column(created_by_type, "VARCHAR(32)", blank()),
        column(updated_at, time, now()),
        column(updated_by_id, &id, zero()),
        column(updated_by_type, "VARCHAR(32)", blank()),
        column(deleted_at, time, None),
        column(deleted_by_id, &id, None),
        column(deleted_by_type, "VARCHAR(32)", None),
    ]
}

fn column(name: &'static str, column_type: &str, default: Option<Expr>) -> ColumnDef {
    let mut column = ColumnDef::new(name);
    column.custom(column_type.to_owned());
    match default {
        Some(default) => column.not_null().default(default),
        None => column.null(),
    };
    column
}

fn dialect(backend: DbBackend) -> SqlDialect {
    match backend {
        DbBackend::Postgres => SqlDialect::Postgres,
        DbBackend::MySql => SqlDialect::MySql,
        DbBackend::Sqlite => SqlDialect::Sqlite,
        other => panic!("audit columns support PostgreSQL, MySQL and SQLite, not {other:?}"),
    }
}
