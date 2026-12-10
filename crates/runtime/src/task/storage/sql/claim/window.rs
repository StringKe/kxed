use super::super::record::PRIORITY_CODES;
use super::super::schema::{LEASED, PENDING};
use super::super::{SqlTaskStore, TaskStoreError};
use sea_orm::sea_query::{
    Alias, Asterisk, Cond, Expr, ExprTrait, Order, Query, SelectStatement, UnionType,
};
use sea_orm::ConnectionTrait;

/// 窗口大小是领取上限的倍数，也是 MySQL 逐批加锁的最多轮数。
pub(in crate::task::storage::sql) const WINDOW: usize = 4;
/// Scheduled 积压里未到期的行很多，按优先级各开一个分支，`due <= now` 才是每个分支内的连续索引区间。
const SCHEDULED: i64 = 0;
/// Queued 与执行中状态的行几乎都已到期，一个分支内按 (priority, due, id) 顺序读取。
const MIXED_STATES: std::ops::Range<i64> = 1..6;
/// 这些状态只由领取写入，行上总有领取时写下的租约；Scheduled 与 Queued 由接纳、释放和重试写入。
const LEASED_STATES: std::ops::Range<i64> = 2..6;
/// 每个领取分支各绑定一次全部声明：Scheduled 三个优先级加 Queued 与四个执行中状态。
const ARMS: usize = PRIORITY_CODES.len() + MIXED_STATES.end as usize - 1;
// SQLite 单语句最多 32766 个绑定参数；声明之外每个分支还有命名空间、游标与 child 排除条件，留出 4096 的余量。
const _: () = assert!(ARMS * 3 * crate::task::storage::MAX_STORE_DECLARATIONS <= 32_766 - 4_096);

#[derive(Clone)]
pub(in crate::task::storage::sql) struct WindowKey {
    pub id: String,
    pub incarnation: String,
    priority: i64,
    due: i64,
}

#[derive(Clone, Copy)]
enum Arm {
    Scheduled(i64),
    Mixed(i64),
}

impl SqlTaskStore {
    /// 按 `(priority, due_unix_ms, id)` 升序归并各分支并截取前 `size` 个候选键（读取开销仅与窗口大小相关），`after` 指定续翻起点。
    pub(super) async fn candidate_window<C: ConnectionTrait>(
        &self,
        connection: &C,
        declarations: &Cond,
        after: Option<&WindowKey>,
        unblocked: Option<&Expr>,
        size: usize,
    ) -> Result<Vec<WindowKey>, TaskStoreError> {
        let bounded = self.driver.bounded_window_arms().then_some(size);
        let scheduled = PRIORITY_CODES
            .iter()
            // 优先级码小于游标的 Scheduled 分支在游标之前已全部读过。
            .filter(|code| after.is_none_or(|key| **code >= key.priority))
            .map(|code| Arm::Scheduled(*code));
        let mut arms = scheduled.chain(MIXED_STATES.map(Arm::Mixed)).map(|arm| {
            let mut select = self.window_arm(arm, declarations, after);
            if let Some(unblocked) = unblocked {
                select.and_where(unblocked.clone());
            }
            bounded_arm(select, arm, bounded)
        });
        let mut union = arms.next().expect("mixed arms are always present");
        for arm in arms {
            union.union(UnionType::All, arm);
        }
        let mut query = match bounded {
            Some(_) => Query::select()
                .column(Asterisk)
                .from_subquery(union, "claim_window")
                .to_owned(),
            None => union,
        };
        ordered(&mut query);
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
                    priority: row.try_get("", "priority").map_err(corrupt)?,
                    due: row.try_get("", "due_unix_ms").map_err(corrupt)?,
                })
            })
            .collect()
    }

    fn window_arm(
        &self,
        arm: Arm,
        declarations: &Cond,
        after: Option<&WindowKey>,
    ) -> SelectStatement {
        let state = match arm {
            Arm::Scheduled(_) => SCHEDULED,
            Arm::Mixed(state) => state,
        };
        let mut select = Query::select()
            .columns(["id", "incarnation", "priority", "due_unix_ms"])
            .from(self.records_table())
            .cond_where(self.scope())
            .and_where(Expr::col("state").eq(state))
            .and_where(Expr::cust(PENDING))
            .and_where(Expr::col("due_unix_ms").lte(self.due_horizon()))
            .and_where(Expr::col("lease_until").lte(self.now()))
            .cond_where(declarations.clone())
            .to_owned();
        if LEASED_STATES.contains(&state) {
            select.and_where(Expr::cust(LEASED));
        }
        if let Arm::Scheduled(code) = arm {
            select.and_where(Expr::col("priority").eq(code));
        }
        let Some(key) = after else {
            return select;
        };
        // 下界单独写成 `>=`，三种数据库都能把它用作索引范围；同一前缀内再排除已读过的键。
        let later = Cond::all().add(Expr::col("due_unix_ms").gte(key.due)).add(
            Cond::any()
                .add(Expr::col("due_unix_ms").gt(key.due))
                .add(Expr::col("id").gt(key.id.clone())),
        );
        match arm {
            Arm::Scheduled(code) if code > key.priority => {}
            Arm::Scheduled(_) => {
                select.cond_where(later);
            }
            Arm::Mixed(_) => {
                select
                    .and_where(Expr::col("priority").gte(key.priority))
                    .cond_where(
                        Cond::any()
                            .add(Expr::col("priority").gt(key.priority))
                            .add(later),
                    );
            }
        }
        select
    }
}

fn ordered(query: &mut SelectStatement) {
    query
        .order_by("priority", Order::Asc)
        .order_by("due_unix_ms", Order::Asc)
        .order_by("id", Order::Asc);
}

fn bounded_arm(mut select: SelectStatement, arm: Arm, limit: Option<usize>) -> SelectStatement {
    let Some(limit) = limit else {
        return select;
    };
    ordered(&mut select);
    select.limit(limit as u64);
    let alias = match arm {
        Arm::Scheduled(code) => format!("claim_scheduled_{}", code + 1),
        Arm::Mixed(state) => format!("claim_state_{state}"),
    };
    Query::select()
        .column(Asterisk)
        .from_subquery(select, Alias::new(alias))
        .to_owned()
}

pub(in crate::task::storage::sql) fn window_keys(table: Alias, keys: &[WindowKey]) -> Cond {
    Cond::all()
        .add(Expr::col((table.clone(), "id")).is_in(keys.iter().map(|key| key.id.clone())))
        .add(
            Expr::tuple([
                Expr::col((table.clone(), "id")),
                Expr::col((table, "incarnation")),
            ])
            .in_tuples(
                keys.iter()
                    .map(|key| (key.id.clone(), key.incarnation.clone())),
            ),
        )
}
