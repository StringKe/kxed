//! 勾选联动：父子关联、半选与 TreeSelect、Cascader 共用的回显策略。算法先把勾选向下传到全部可用后代，再自底向上汇总，禁用节点既不被传到也不参与汇总。

use super::index::TreeIndex;
use std::collections::{BTreeSet, HashSet};

/// 一次联动的结果。`half` 是半选节点，只用于展示 `aria-checked="mixed"`，不进值。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeCheckState {
    pub checked: BTreeSet<String>,
    pub half: BTreeSet<String>,
}

/// TreeSelect 与多选 Cascader 的值里放哪些勾选节点，分 `SHOW_ALL`、`SHOW_PARENT`、`SHOW_CHILD`。被省略的节点都能由保留的节点经联动重建；禁用节点不参与联动，勾选时总是保留。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShowChecked {
    #[default]
    All,
    Parent,
    Child,
}

/// 按父子关联把一组勾选 id 规范成完整勾选集合与半选集合。树里不存在的 id 直接丢掉。
pub fn conduct(
    nodes: &[super::TreeNode],
    keys: impl IntoIterator<Item = String>,
) -> TreeCheckState {
    conduct_index(&TreeIndex::new(nodes), keys)
}

pub(crate) fn conduct_index(
    index: &TreeIndex,
    keys: impl IntoIterator<Item = String>,
) -> TreeCheckState {
    let mut checked: BTreeSet<String> = keys.into_iter().filter(|id| index.contains(id)).collect();
    let mut expanded: HashSet<&str> = HashSet::new();
    let mut stack: Vec<&str> = checked
        .iter()
        .filter(|id| !index.is_disabled(id))
        .map(String::as_str)
        .collect();
    let mut added = Vec::new();
    while let Some(id) = stack.pop() {
        if !expanded.insert(id) {
            continue;
        }
        for child in index.children(id) {
            if !index.is_disabled(child) {
                added.push(child.clone());
                stack.push(child.as_str());
            }
        }
    }
    checked.extend(added);
    let mut half = BTreeSet::new();
    for parent in index.parents_deepest_first() {
        if index.is_disabled(parent) {
            continue;
        }
        let enabled: Vec<&String> = index
            .children(parent)
            .iter()
            .filter(|child| !index.is_disabled(child))
            .collect();
        if enabled.is_empty() {
            continue;
        }
        let all = enabled.iter().all(|child| checked.contains(*child));
        let any = enabled
            .iter()
            .any(|child| checked.contains(*child) || half.contains(*child));
        if all {
            checked.insert(parent.to_string());
        } else {
            checked.remove(parent);
            if any {
                half.insert(parent.to_string());
            }
        }
    }
    TreeCheckState { checked, half }
}

/// 切换一个节点的勾选。未知或禁用节点返回 `None`，调用方据此判定这次操作不成立；严格模式下父子互不影响，只翻转它自己。
pub(crate) fn toggle_check(
    index: &TreeIndex,
    current: &BTreeSet<String>,
    id: &str,
    strict: bool,
) -> Option<BTreeSet<String>> {
    if !index.contains(id) || index.is_disabled(id) {
        return None;
    }
    let mut next = if strict {
        current.clone()
    } else {
        conduct_index(index, current.iter().cloned()).checked
    };
    if strict {
        if !next.remove(id) {
            next.insert(id.to_string());
        }
        return Some(next);
    }
    if next.contains(id) {
        next.remove(id);
        for other in index
            .descendants(id, true)
            .into_iter()
            .chain(index.ancestors(id))
        {
            next.remove(&other);
        }
    } else {
        next.insert(id.to_string());
    }
    Some(conduct_index(index, next).checked)
}

/// 把完整勾选集合按回显策略折成值，顺序与页面从上到下一致。
pub(crate) fn strategy_values(
    index: &TreeIndex,
    checked: &BTreeSet<String>,
    strategy: ShowChecked,
) -> Vec<String> {
    index
        .order()
        .iter()
        .filter(|id| checked.contains(*id))
        .filter(|id| match strategy {
            ShowChecked::All => true,
            ShowChecked::Parent => {
                index.is_disabled(id)
                    || index
                        .parent(id)
                        .is_none_or(|parent| index.is_disabled(parent) || !checked.contains(parent))
            }
            ShowChecked::Child => {
                index.is_disabled(id)
                    || index
                        .children(id)
                        .iter()
                        .all(|child| index.is_disabled(child))
            }
        })
        .cloned()
        .collect()
}
