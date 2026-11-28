//! 多选 Cascader 的勾选集合。选项树按路径映射成 `TreeNode`，联动与 `ShowChecked` 折叠直接复用树组件的算法，两个组件对同一棵树、同一组勾选因此得到同样的值。
//! 树里找不到的路径（懒加载尚未取回的层级）原样保留在末尾。

use super::tree::{Node, Path};
use crate::sdui::tree::{conduct_index, strategy_values, toggle_check, TreeCheckState, TreeIndex};
use crate::sdui::{ShowChecked, TreeNode};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    Checked,
    Mixed,
    Unchecked,
}

impl Mark {
    pub fn aria(self) -> &'static str {
        match self {
            Self::Checked => "true",
            Self::Mixed => "mixed",
            Self::Unchecked => "false",
        }
    }
}

pub(super) struct Checked {
    index: TreeIndex,
    paths: BTreeMap<String, Path>,
    state: TreeCheckState,
    unknown: Vec<Path>,
}

impl Checked {
    pub fn new(roots: &[Node], values: &[Path]) -> Self {
        let mut paths = BTreeMap::new();
        let index = TreeIndex::new(&tree_nodes(roots, &[], &mut paths));
        let mut known = Vec::new();
        let mut unknown: Vec<Path> = Vec::new();
        for path in values {
            let id = key(path);
            if index.contains(&id) {
                known.push(id);
            } else if !unknown.contains(path) {
                unknown.push(path.clone());
            }
        }
        let state = conduct_index(&index, known);
        Self {
            index,
            paths,
            state,
            unknown,
        }
    }

    pub fn mark(&self, path: &Path) -> Mark {
        let id = key(path);
        if self.state.checked.contains(&id) {
            Mark::Checked
        } else if self.state.half.contains(&id) {
            Mark::Mixed
        } else {
            Mark::Unchecked
        }
    }

    /// 当前勾选按策略折叠后的字段值，已选项标签与写回的值都用它。
    pub fn values(&self, strategy: ShowChecked) -> Vec<Path> {
        self.fold(&self.state.checked, strategy)
    }

    /// 切换一个节点后的完整字段值。禁用或不存在的节点不改变勾选。
    pub fn toggled(&self, path: &Path, strategy: ShowChecked) -> Vec<Path> {
        match toggle_check(&self.index, &self.state.checked, &key(path), false) {
            Some(next) => self.fold(&next, strategy),
            None => self.values(strategy),
        }
    }

    fn fold(&self, checked: &BTreeSet<String>, strategy: ShowChecked) -> Vec<Path> {
        strategy_values(&self.index, checked, strategy)
            .iter()
            .filter_map(|id| self.paths.get(id).cloned())
            .chain(self.unknown.iter().cloned())
            .collect()
    }
}

/// 路径的 JSON 文本作节点 id：段里可以含任意字符，拼接分隔符会产生歧义。
fn key(path: &Path) -> String {
    serde_json::to_string(path).expect("cascader path serializes")
}

fn tree_nodes(
    nodes: &[Node],
    prefix: &[String],
    paths: &mut BTreeMap<String, Path>,
) -> Vec<TreeNode> {
    nodes
        .iter()
        .map(|node| {
            let mut path = prefix.to_vec();
            path.push(node.value.clone());
            let id = key(&path);
            let children = tree_nodes(&node.children, &path, paths);
            paths.entry(id.clone()).or_insert(path);
            let tree_node = TreeNode::new(id, node.label.clone()).disabled_if(node.disabled);
            if node.lazy && node.children.is_empty() {
                tree_node.lazy()
            } else {
                tree_node.children(children)
            }
        })
        .collect()
}
