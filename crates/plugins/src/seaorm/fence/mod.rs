//! fence 条件写：多实例切换期间同一 Resident 可能短暂并存两个持有者，业务行通过单调递增的 fence 仅接纳当前持有者的写入。
//! 语句全部由 `sea_query` 构造，SQLite、PostgreSQL 与 MySQL 共用；fence 列是 BIGINT，id 列是主键。

#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests;

use crate::seaorm::AsConnection;
use sea_orm::sea_query::{Asterisk, Expr, ExprTrait, OnConflict, Query};
use sea_orm::{ConnectionTrait, DbErr, QueryResult, TransactionTrait};

/// 带 fence 列的业务表，三个字段都是列名。`claim` 只把行上的 fence 抬到不小于已存值的本次 fence，`commit` 只在行上 fence 仍等于本次 fence 时写入，被接管的前任 owner 的迟到写入因此影响 0 行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FencedTable {
    pub table: &'static str,
    pub id: &'static str,
    pub fence: &'static str,
}

impl FencedTable {
    /// 激活时在一个事务内依次执行下面三条语句。读回的 fence 不等于本次 fence 说明更新的 owner 已接管，返回 None；相同 fence 重复 claim 放行。`defaults` 是 id 与 fence 之外业务列的初始值，只在行不存在时写入，返回的整行供调用方取业务列。
    ///
    /// ```sql
    /// INSERT INTO <table> (<id>, <fence>, <defaults>) VALUES ($id, 0, ...) ON CONFLICT (<id>) DO UPDATE SET <id> = excluded.<id>;
    /// UPDATE <table> SET <fence> = $fence WHERE <id> = $id AND <fence> <= $fence;
    /// SELECT * FROM <table> WHERE <id> = $id;
    /// ```
    pub async fn claim(
        &self,
        db: &impl AsConnection<Connection: TransactionTrait>,
        id: &str,
        fence: u64,
        defaults: impl IntoIterator<Item = (&'static str, Expr)>,
    ) -> Result<Option<QueryResult>, DbErr> {
        let fence = column(fence)?;
        let (names, values): (Vec<_>, Vec<_>) = defaults.into_iter().unzip();
        let insert = Query::insert()
            .into_table(self.table)
            .columns([self.id, self.fence].into_iter().chain(names))
            .values_panic([Expr::val(id), Expr::val(0_i64)].into_iter().chain(values))
            .on_conflict(
                OnConflict::column(self.id)
                    .update_column(self.id)
                    .to_owned(),
            )
            .to_owned();
        let raise = Query::update()
            .table(self.table)
            .value(self.fence, fence)
            .and_where(Expr::col(self.id).eq(id))
            .and_where(Expr::col(self.fence).lte(fence))
            .to_owned();
        let select = Query::select()
            .column(Asterisk)
            .from(self.table)
            .and_where(Expr::col(self.id).eq(id))
            .to_owned();
        let txn = db.as_connection().begin().await?;
        txn.execute(&insert).await?;
        txn.execute(&raise).await?;
        let row = txn
            .query_one(&select)
            .await?
            .ok_or_else(|| DbErr::RecordNotFound(id.to_owned()))?;
        txn.commit().await?;
        // 按读回的 fence 判断，不依赖驱动是否开启 FOUND_ROWS：未开启时 MySQL 只计实际改变的行，相同 fence 的重复 claim 会报 0 行。
        let stored: i64 = row.try_get("", self.fence)?;
        Ok((stored == fence).then_some(row))
    }

    /// 只有行上的 fence 仍是本次 fence 时写入 `values`，恰好影响 1 行返回 true；已被更大 fence 接管时返回 false。
    /// MySQL 与 TiDB 上写入值不变时也要计 1 行，依赖 sqlx-mysql 握手开启的 `CLIENT_FOUND_ROWS`（按匹配行计数）。
    ///
    /// ```sql
    /// UPDATE <table> SET <values> WHERE <id> = $id AND <fence> = $fence;
    /// ```
    pub async fn commit(
        &self,
        db: &impl AsConnection,
        id: &str,
        fence: u64,
        values: impl IntoIterator<Item = (&'static str, Expr)>,
    ) -> Result<bool, DbErr> {
        let update = Query::update()
            .table(self.table)
            .values(values)
            .and_where(Expr::col(self.id).eq(id))
            .and_where(Expr::col(self.fence).eq(column(fence)?))
            .to_owned();
        let updated = db.as_connection().execute(&update).await?;
        Ok(updated.rows_affected() == 1)
    }
}

/// fence 的高 32 位是激活时刻的 unix 秒，在 2038 年之前都落在 BIGINT 正数范围内。
fn column(fence: u64) -> Result<i64, DbErr> {
    i64::try_from(fence).map_err(|_| DbErr::Custom(format!("fence {fence} exceeds BIGINT")))
}
