//! 计数器表与 fence 条件写。语句由 sea_query 构造，SQLite、PostgreSQL 与 MySQL 共用同一份逻辑。

use kxed::plugins::seaorm::sea_orm::sea_query::{
    ColumnDef, Expr, ExprTrait, OnConflict, Query, Table,
};
use kxed::plugins::seaorm::sea_orm::{
    ConnectionTrait, DatabaseConnection, DbErr, TransactionTrait,
};

const TABLE: &str = "resident_counters";
const ID: &str = "id";
const VALUE: &str = "value";
const FENCE: &str = "fence";

pub(crate) async fn ensure_table(db: &DatabaseConnection) -> Result<(), DbErr> {
    let table = Table::create()
        .table(TABLE)
        .if_not_exists()
        .col(ColumnDef::new(ID).string_len(128).not_null().primary_key())
        .col(ColumnDef::new(VALUE).big_integer().not_null())
        .col(ColumnDef::new(FENCE).big_integer().not_null())
        .to_owned();
    db.execute(&table).await.map(|_| ())
}

/// fence 的高 32 位是激活时刻的 unix 秒，在 2038 年之前都落在 BIGINT 正数范围内。
fn column(fence: u64) -> Result<i64, DbErr> {
    i64::try_from(fence).map_err(|_| DbErr::Custom(format!("fence {fence} exceeds BIGINT")))
}

/// 激活时把行的 fence 抬到本次激活的值。行上已有更大的 fence 说明更新的 owner 已接管，返回 None；
/// 相同 fence 重复 claim 放行（同一次激活内 fence 不变）。返回接管时的计数值。
pub(crate) async fn claim(
    db: &DatabaseConnection,
    id: &str,
    fence: u64,
) -> Result<Option<i64>, DbErr> {
    let fence = column(fence)?;
    let txn = db.begin().await?;
    let insert = Query::insert()
        .into_table(TABLE)
        .columns([ID, VALUE, FENCE])
        .values_panic([Expr::val(id), Expr::val(0_i64), Expr::val(0_i64)])
        .on_conflict(OnConflict::column(ID).update_column(ID).to_owned())
        .to_owned();
    txn.execute(&insert).await?;
    let raise = Query::update()
        .table(TABLE)
        .value(FENCE, fence)
        .and_where(Expr::col(ID).eq(id))
        .and_where(Expr::col(FENCE).lte(fence))
        .to_owned();
    txn.execute(&raise).await?;
    let select = Query::select()
        .columns([VALUE, FENCE])
        .from(TABLE)
        .and_where(Expr::col(ID).eq(id))
        .to_owned();
    let row = txn
        .query_one(&select)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(id.to_owned()))?;
    txn.commit().await?;
    // 按读回的 fence 判断而不看影响行数：MySQL 默认只计实际改变的行，相同 fence 的重复 claim 会报 0。
    let stored: i64 = row.try_get("", FENCE)?;
    if stored != fence {
        return Ok(None);
    }
    Ok(Some(row.try_get("", VALUE)?))
}

/// 只有行上的 fence 仍是本次激活的值时写入；前任的迟到写入影响 0 行，返回 false。
pub(crate) async fn commit(
    db: &DatabaseConnection,
    id: &str,
    fence: u64,
    value: i64,
) -> Result<bool, DbErr> {
    let update = Query::update()
        .table(TABLE)
        .value(VALUE, value)
        .and_where(Expr::col(ID).eq(id))
        .and_where(Expr::col(FENCE).eq(column(fence)?))
        .to_owned();
    Ok(db.execute(&update).await?.rows_affected() == 1)
}

#[cfg(test)]
pub(crate) async fn read(db: &DatabaseConnection, id: &str) -> Result<Option<(i64, u64)>, DbErr> {
    let select = Query::select()
        .columns([VALUE, FENCE])
        .from(TABLE)
        .and_where(Expr::col(ID).eq(id))
        .to_owned();
    let Some(row) = db.query_one(&select).await? else {
        return Ok(None);
    };
    let fence: i64 = row.try_get("", FENCE)?;
    Ok(Some((row.try_get("", VALUE)?, fence as u64)))
}
