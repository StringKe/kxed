use super::super::schema::{LEASED, PENDING};
use super::super::{SqlTaskStore, TaskStoreError, TABLE};
use sea_orm::sea_query::{
    Alias, Asterisk, Cond, Expr, ExprTrait, Order, Query, SelectStatement, UnionType,
};
use sea_orm::ConnectionTrait;

/// 窗口大小是领取上限的倍数，也是 MySQL 逐批加锁的最多轮数。
pub(in crate::storage::sql) const WINDOW: usize = 4;
const CLAIMABLE_STATES: std::ops::Range<i64> = 0..6;
/// 这些状态只由领取写入，行上总有领取时写下的租约；Scheduled 与 Queued 由接纳、释放和重试写入。
const LEASED_STATES: std::ops::Range<i64> = 2..6;

#[derive(Clone)]
pub(in crate::storage::sql) struct WindowKey {
    pub id: String,
    pub incarnation: String,
    due: i64,
}

impl SqlTaskStore {
    /// 每个未结束状态沿 (namespace, state, due_unix_millis, id) 索引有序读取，归并后只保留前 `size` 个键。
    /// 读取量取决于窗口大小，不随积压量增长；`after` 从上一窗口的最后一个键之后继续。
    pub(super) async fn candidate_window<C: ConnectionTrait>(
        &self,
        connection: &C,
        declarations: &Cond,
        after: Option<&WindowKey>,
        unblocked: Option<&Expr>,
        size: usize,
    ) -> Result<Vec<WindowKey>, TaskStoreError> {
        let bounded = self.driver.bounded_window_arms().then_some(size);
        let arm = |state| {
            let mut arm = self.window_arm(state, declarations, after);
            if let Some(unblocked) = unblocked {
                arm.and_where(unblocked.clone());
            }
            bounded_arm(arm, state, bounded)
        };
        let mut union = arm(CLAIMABLE_STATES.start);
        for state in CLAIMABLE_STATES.skip(1) {
            union.union(UnionType::All, arm(state));
        }
        let mut query = match bounded {
            Some(_) => Query::select()
                .column(Asterisk)
                .from_subquery(union, "claim_window")
                .to_owned(),
            None => union,
        };
        query
            .order_by("due_unix_millis", Order::Asc)
            .order_by("id", Order::Asc);
        let corrupt = |_| TaskStoreError::CorruptRecord;
        connection
            .query_all_raw(self.limited(&query, size as u64))
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .into_iter()
            .map(|row| {
                Ok(WindowKey {
                    id: row.try_get("", "id").map_err(corrupt)?,
                    incarnation: row.try_get("", "incarnation").map_err(corrupt)?,
                    due: row.try_get("", "due_unix_millis").map_err(corrupt)?,
                })
            })
            .collect()
    }

    fn window_arm(
        &self,
        state: i64,
        declarations: &Cond,
        after: Option<&WindowKey>,
    ) -> SelectStatement {
        let mut arm = Query::select()
            .columns(["id", "incarnation", "due_unix_millis"])
            .from(TABLE)
            .cond_where(self.scope())
            .and_where(Expr::col("state").eq(state))
            .and_where(Expr::cust(PENDING))
            .and_where(Expr::col("due_unix_millis").lte(self.now()))
            .and_where(Expr::col("lease_until").lte(self.now()))
            .cond_where(declarations.clone())
            .to_owned();
        if LEASED_STATES.contains(&state) {
            arm.and_where(Expr::cust(LEASED));
        }
        if let Some(key) = after {
            // 下界单独写成 `>=`，三种数据库都能把它用作索引范围；同一 due 内再按 id 排除已读过的键。
            arm.and_where(Expr::col("due_unix_millis").gte(key.due))
                .cond_where(
                    Cond::any()
                        .add(Expr::col("due_unix_millis").gt(key.due))
                        .add(Expr::col("id").gt(key.id.clone())),
                );
        }
        arm
    }
}

fn bounded_arm(mut arm: SelectStatement, state: i64, limit: Option<usize>) -> SelectStatement {
    let Some(limit) = limit else {
        return arm;
    };
    arm.order_by("due_unix_millis", Order::Asc)
        .order_by("id", Order::Asc)
        .limit(limit as u64);
    Query::select()
        .column(Asterisk)
        .from_subquery(arm, Alias::new(format!("claim_state_{state}")))
        .to_owned()
}

pub(in crate::storage::sql) fn window_keys(keys: &[WindowKey]) -> Cond {
    Cond::all()
        .add(Expr::col((TABLE, "id")).is_in(keys.iter().map(|key| key.id.clone())))
        .add(
            Expr::tuple([Expr::col((TABLE, "id")), Expr::col((TABLE, "incarnation"))]).in_tuples(
                keys.iter()
                    .map(|key| (key.id.clone(), key.incarnation.clone())),
            ),
        )
}
