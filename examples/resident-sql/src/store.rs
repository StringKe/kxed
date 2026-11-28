//! 计数器表。fence 条件写由 `FencedTable` 完成，SQLite、PostgreSQL 与 MySQL 共用同一份逻辑。

use kxed::plugins::seaorm::fence::FencedTable;
use kxed::plugins::seaorm::sea_orm::sea_query::{
    ColumnDef, Expr, Table, TableCreateStatement, TableDropStatement,
};
use kxed::plugins::seaorm::sea_orm::{DatabaseConnection, DbErr};

const VALUE: &str = "value";
const COUNTERS: FencedTable = FencedTable {
    table: "resident_counters",
    id: "id",
    fence: "fence",
};

/// 建表语句只由启动迁移执行，`activate` 不跑 DDL。
pub(crate) fn create_table() -> TableCreateStatement {
    Table::create()
        .table(COUNTERS.table)
        .if_not_exists()
        .col(
            ColumnDef::new(COUNTERS.id)
                .string_len(128)
                .not_null()
                .primary_key(),
        )
        .col(ColumnDef::new(VALUE).big_integer().not_null())
        .col(ColumnDef::new(COUNTERS.fence).big_integer().not_null())
        .to_owned()
}

pub(crate) fn drop_table() -> TableDropStatement {
    Table::drop().table(COUNTERS.table).to_owned()
}

/// 激活时接管计数行，返回接管时的计数值；更新的 owner 已接管时返回 None。
pub(crate) async fn claim(
    db: &DatabaseConnection,
    id: &str,
    fence: u64,
) -> Result<Option<i64>, DbErr> {
    match COUNTERS
        .claim(db, id, fence, [(VALUE, Expr::val(0_i64))])
        .await?
    {
        Some(row) => Ok(Some(row.try_get("", VALUE)?)),
        None => Ok(None),
    }
}

/// 只有行上的 fence 仍是本次激活的值时写入；前任的迟到写入返回 false。
pub(crate) async fn commit(
    db: &DatabaseConnection,
    id: &str,
    fence: u64,
    value: i64,
) -> Result<bool, DbErr> {
    COUNTERS
        .commit(db, id, fence, [(VALUE, Expr::val(value))])
        .await
}

#[cfg(test)]
pub(crate) async fn read(db: &DatabaseConnection, id: &str) -> Result<Option<(i64, u64)>, DbErr> {
    use kxed::plugins::seaorm::sea_orm::sea_query::{ExprTrait, Query};
    use kxed::plugins::seaorm::sea_orm::ConnectionTrait;
    let select = Query::select()
        .columns([VALUE, COUNTERS.fence])
        .from(COUNTERS.table)
        .and_where(Expr::col(COUNTERS.id).eq(id))
        .to_owned();
    let Some(row) = db.query_one(&select).await? else {
        return Ok(None);
    };
    let fence: i64 = row.try_get("", COUNTERS.fence)?;
    Ok(Some((row.try_get("", VALUE)?, fence as u64)))
}
