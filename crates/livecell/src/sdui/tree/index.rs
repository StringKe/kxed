//! 节点树的扁平索引：父子关系、禁用标记与先序顺序。勾选联动、过滤、校验与焦点判定都读它，每次渲染或事件按当前节点重建一次，代价是线性的。

use super::node::TreeNode;
use std::collections::{BTreeSet, HashMap};

struct Entry {
    parent: Option<String>,
    children: Vec<String>,
    disabled: bool,
    loaded: bool,
    label: String,
}

pub(crate) struct TreeIndex {
    entries: HashMap<String, Entry>,
    order: Vec<String>,
}

impl TreeIndex {
    /// 重复 id 只收第一次出现的节点，后面的整棵子树不进索引，与渲染时的去重一致。
    pub fn new(nodes: &[TreeNode]) -> Self {
        let mut index = Self {
            entries: HashMap::new(),
            order: Vec::new(),
        };
        let mut pending = vec![(nodes.iter(), None::<&str>)];
        while let Some((nodes, parent)) = pending.last_mut() {
            let Some(node) = nodes.next() else {
                pending.pop();
                continue;
            };
            if index.entries.contains_key(&node.id) {
                continue;
            }
            index.order.push(node.id.clone());
            index.entries.insert(
                node.id.clone(),
                Entry {
                    parent: parent.map(str::to_owned),
                    children: Vec::new(),
                    disabled: node.disabled,
                    loaded: node.children.is_some(),
                    label: node.label.clone(),
                },
            );
            if let Some(parent) = parent.and_then(|id| index.entries.get_mut(id)) {
                parent.children.push(node.id.clone());
            }
            if let Some(children) = &node.children {
                pending.push((children.iter(), Some(&node.id)));
            }
        }
        index
    }

    pub fn contains(&self, id: &str) -> bool {
        self.entries.contains_key(id)
    }

    pub fn is_disabled(&self, id: &str) -> bool {
        self.entries.get(id).is_some_and(|entry| entry.disabled)
    }

    pub fn is_loaded(&self, id: &str) -> bool {
        self.entries.get(id).is_some_and(|entry| entry.loaded)
    }

    pub fn label(&self, id: &str) -> Option<&str> {
        self.entries.get(id).map(|entry| entry.label.as_str())
    }

    pub fn parent(&self, id: &str) -> Option<&str> {
        self.entries.get(id)?.parent.as_deref()
    }

    pub fn children(&self, id: &str) -> &[String] {
        self.entries
            .get(id)
            .map(|entry| entry.children.as_slice())
            .unwrap_or(&[])
    }

    /// 先序顺序，值的输出顺序与页面上从上到下的顺序一致。
    pub fn order(&self) -> &[String] {
        &self.order
    }

    /// 从父到根的祖先链，不含自身。
    pub fn ancestors(&self, id: &str) -> Vec<String> {
        let mut chain = Vec::new();
        let mut current = self.parent(id);
        while let Some(parent) = current {
            chain.push(parent.to_string());
            current = self.parent(parent);
        }
        chain
    }

    /// 全部后代。`skip_disabled` 时禁用节点连同它的子树都不算，勾选联动不穿过禁用节点。
    pub fn descendants(&self, id: &str, skip_disabled: bool) -> Vec<String> {
        let mut found = Vec::new();
        let mut stack: Vec<&str> = self.children(id).iter().rev().map(String::as_str).collect();
        while let Some(current) = stack.pop() {
            if skip_disabled && self.is_disabled(current) {
                continue;
            }
            found.push(current.to_string());
            stack.extend(self.children(current).iter().rev().map(String::as_str));
        }
        found
    }

    pub fn is_descendant(&self, id: &str, ancestor: &str) -> bool {
        std::iter::successors(self.parent(id), |id| self.parent(id))
            .any(|candidate| candidate == ancestor)
    }

    /// 先序遍历保证父节点在所有后代之前，反向遍历即可从子向父汇总。
    pub fn branches(&self) -> impl DoubleEndedIterator<Item = (&str, &[String])> {
        self.order.iter().filter_map(|id| {
            let entry = &self.entries[id];
            (!entry.disabled && !entry.children.is_empty())
                .then_some((id.as_str(), entry.children.as_slice()))
        })
    }

    /// 只留下树里存在的 id，按先序排好并去重。
    pub fn known(&self, ids: impl IntoIterator<Item = String>) -> Vec<String> {
        let wanted: BTreeSet<String> = ids.into_iter().filter(|id| self.contains(id)).collect();
        self.order
            .iter()
            .filter(|id| wanted.contains(*id))
            .cloned()
            .collect()
    }
}
