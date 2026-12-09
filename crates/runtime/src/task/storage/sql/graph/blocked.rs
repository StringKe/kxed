use super::links::GraphKey;
use super::SqlTaskStore;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query};
use std::collections::BTreeMap;

/// 超出上限的 root 不进入排除条件，仍逐页读取并在进程内过滤，只影响领取耗时不影响结果。
const MAX_BLOCKED_ROOTS: usize = 64;

/// 单次领取内已确认暂不可领的子任务范围（在途已满时覆盖整图，否则覆盖重排窗口之后的序号），供后续翻页在数据库侧直接排除。
#[derive(Default)]
pub(in crate::task::storage::sql) struct BlockedChildren(BTreeMap<GraphKey, u32>);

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
    pub(in crate::task::storage::sql) fn unblocked_children(
        &self,
        blocked: &BlockedChildren,
    ) -> Option<Expr> {
        if blocked.0.is_empty() {
            return None;
        }
        let children_table = self.graph_children_table();
        let records = self.records_table();
        let roots = blocked
            .0
            .iter()
            .fold(Cond::any(), |roots, ((id, incarnation), from)| {
                roots.add(
                    Cond::all()
                        .add(Expr::col((children_table.clone(), "root_id")).eq(id.to_string()))
                        .add(
                            Expr::col((children_table.clone(), "root_incarnation"))
                                .eq(const_hex::encode(incarnation)),
                        )
                        .add(Expr::col((children_table.clone(), "ordinal")).gte(i64::from(*from))),
                )
            });
        let children = Query::select()
            .columns(["task_id", "task_incarnation"].map(|column| (children_table.clone(), column)))
            .from(children_table.clone())
            .and_where(Expr::col((children_table, "namespace")).eq(self.namespace.clone()))
            .cond_where(roots)
            .to_owned();
        Some(
            Expr::tuple([
                Expr::col((records.clone(), "id")),
                Expr::col((records, "incarnation")),
            ])
            .not_in_subquery(children),
        )
    }
}
