use super::links::GraphKey;
use super::{SqlTaskStore, CHILDREN};
use crate::storage::sql::TABLE;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query};
use std::collections::BTreeMap;

/// 超出上限的 root 不进入排除条件，仍逐页读取并在进程内过滤，只影响领取耗时不影响结果。
const MAX_BLOCKED_ROOTS: usize = 64;

/// 一次领取内已确认暂不可领的 child：root 在途已满时是整张图，否则是顺序窗口之后的 ordinal。
/// child 的 due 恒为 0 且 id 与 ordinal 无关，不排除时每页只有少量可领候选，领取要翻完整张图。
#[derive(Default)]
pub(in crate::storage::sql) struct BlockedChildren(BTreeMap<GraphKey, u32>);

impl BlockedChildren {
    /// `from_ordinal` 为 `None` 表示最新统计下该图没有被挡住的 child。
    pub fn update(&mut self, root: GraphKey, from_ordinal: Option<u32>) {
        match from_ordinal {
            Some(ordinal) if self.0.len() < MAX_BLOCKED_ROOTS || self.0.contains_key(&root) => {
                self.0.insert(root, ordinal);
            }
            Some(_) => {}
            None => {
                self.0.remove(&root);
            }
        }
    }
}

impl SqlTaskStore {
    /// 不相关子查询每条语句只按 root 主键前缀读一次 child，不依赖 namespace 统计为每个候选选择索引。
    pub(in crate::storage::sql) fn unblocked_children(
        &self,
        blocked: &BlockedChildren,
    ) -> Option<Expr> {
        if blocked.0.is_empty() {
            return None;
        }
        let roots = blocked
            .0
            .iter()
            .fold(Cond::any(), |roots, ((id, incarnation), from)| {
                roots.add(
                    Cond::all()
                        .add(Expr::col((CHILDREN, "root_id")).eq(id.to_string()))
                        .add(
                            Expr::col((CHILDREN, "root_incarnation"))
                                .eq(const_hex::encode(incarnation)),
                        )
                        .add(Expr::col((CHILDREN, "ordinal")).gte(i64::from(*from))),
                )
            });
        let children = Query::select()
            .columns(["task_id", "task_incarnation"].map(|column| (CHILDREN, column)))
            .from(CHILDREN)
            .and_where(Expr::col((CHILDREN, "namespace")).eq(self.namespace.clone()))
            .cond_where(roots)
            .to_owned();
        Some(
            Expr::tuple([Expr::col((TABLE, "id")), Expr::col((TABLE, "incarnation"))])
                .not_in_subquery(children),
        )
    }
}
