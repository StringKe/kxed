//! 树形勾选的父子联动。浏览器只发 `{"$toggle": key}`，联动在服务端按应用时已经取回的树计算：
//! 勾选父行带上全部后代，子行全部勾中时父行随之勾中，取消任一节点同时取消它的全部祖先。
//! `check_strictly` 关闭联动，每个节点独立勾选。

use super::expansion::{key_text, SET_TOGGLE};
use super::TableState;
use crate::sdui::table::records::{tree, Record};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};

/// 一个勾选框的三态。`Mixed` 表示自身未选而有后代被选，渲染成 indeterminate。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowCheckState {
    Checked,
    Mixed,
    Unchecked,
}

impl TableState {
    /// 选中路径上的更新重新启用选中集合。全选意图取应用那一刻已取回的全部 key，切换意图按联动规则解析，两者都排进待写回队列；浏览器写回的数组原样作为下一次联动的基准。
    pub(super) fn apply_selection(&mut self, value: &Value) {
        let base = self.selection_base();
        self.selection_stale = false;
        let resolved = if value.get(super::SELECT_PAGE) == Some(&Value::Bool(true)) {
            Some(self.loaded_keys())
        } else {
            value
                .get(SET_TOGGLE)
                .and_then(key_text)
                .map(|key| self.toggled(&base, &key))
        };
        match resolved {
            Some(keys) => {
                self.write_back(self.selected_path(), keys.clone());
                self.selection_base = keys.clone();
                self.selected_page = Some(keys);
            }
            None => {
                self.selected_page = None;
                self.selection_base = stored_array(value);
            }
        }
    }

    /// 一个节点在给定选中集合下的勾选态。
    pub fn check_state(&self, key: &str, selected: &[String]) -> RowCheckState {
        if selected.iter().any(|item| item == key) {
            return RowCheckState::Checked;
        }
        if self.check_strictly || selected.is_empty() {
            return RowCheckState::Unchecked;
        }
        let mixed = self.find_record(key).is_some_and(|record| {
            if selected.len() <= 16 {
                has_selected_descendant(record, &|child| selected.iter().any(|item| item == child))
            } else {
                let set: HashSet<&str> = selected.iter().map(String::as_str).collect();
                has_selected_descendant(record, &|child| set.contains(child))
            }
        });
        if mixed {
            RowCheckState::Mixed
        } else {
            RowCheckState::Unchecked
        }
    }

    /// 一次自底向上遍历计算全部已取回行的勾选态，避免表体逐行渲染时重复扫描子树与选中集合。
    pub(crate) fn check_states<'a>(
        &'a self,
        selected: &[String],
    ) -> HashMap<&'a str, RowCheckState> {
        let mut out = HashMap::new();
        if selected.is_empty() {
            return out;
        }
        let selected_set: HashSet<&str> = selected.iter().map(String::as_str).collect();
        collect_check_states(self.records(), &selected_set, self.check_strictly, &mut out);
        out
    }

    /// 已勾中的父行取回子行之后，子行一并勾上。
    pub(super) fn extend_selection(&mut self, parent: &str) {
        if self.check_strictly || self.selection_stale {
            return;
        }
        let mut base = self.selection_base();
        if !base.iter().any(|key| key == parent) {
            return;
        }
        let Some(record) = self.find_record(parent) else {
            return;
        };
        for key in tree::descendants(record) {
            if !base.contains(&key) {
                base.push(key);
            }
        }
        let keys = self.in_tree_order(&base.into_iter().collect());
        self.write_back(self.selected_path(), keys.clone());
        self.selection_base = keys.clone();
        self.selected_page = Some(keys);
    }

    fn selection_base(&self) -> Vec<String> {
        if self.selection_stale {
            Vec::new()
        } else {
            self.selection_base.clone()
        }
    }

    fn toggled(&self, base: &[String], key: &str) -> Vec<String> {
        let loaded: BTreeSet<String> = self.loaded_keys().into_iter().collect();
        let mut set: BTreeSet<String> = base
            .iter()
            .filter(|item| loaded.contains(*item))
            .cloned()
            .collect();
        let Some(record) = self.find_record(key) else {
            return self.in_tree_order(&set);
        };
        let checked = set.contains(key);
        if self.check_strictly {
            if !checked {
                set.insert(key.to_string());
            } else {
                set.remove(key);
            }
            return self.in_tree_order(&set);
        }
        let descendants = tree::descendants(record);
        let mut ancestors = tree::lineage(self.records(), key);
        ancestors.pop();
        if checked {
            set.remove(key);
            for item in descendants.iter().chain(ancestors.iter()) {
                set.remove(item);
            }
        } else {
            set.insert(key.to_string());
            set.extend(descendants);
            for ancestor in ancestors.iter().rev() {
                let full = self
                    .find_record(ancestor)
                    .and_then(|node| node.children())
                    .is_some_and(|children| children.iter().all(|child| set.contains(child.key())));
                if !full {
                    break;
                }
                set.insert(ancestor.clone());
            }
        }
        self.in_tree_order(&set)
    }

    /// 选中集合按树的深度优先顺序排列，写回 store 的数组因此稳定，不随勾选先后变化。
    fn in_tree_order(&self, set: &BTreeSet<String>) -> Vec<String> {
        self.loaded_keys()
            .into_iter()
            .filter(|key| set.contains(key))
            .collect()
    }
}

fn has_selected_descendant(record: &Record, is_selected: &impl Fn(&str) -> bool) -> bool {
    record.children().is_some_and(|children| {
        children
            .iter()
            .any(|child| is_selected(child.key()) || has_selected_descendant(child, is_selected))
    })
}

fn collect_check_states<'a>(
    records: &'a [Record],
    selected: &HashSet<&str>,
    strictly: bool,
    out: &mut HashMap<&'a str, RowCheckState>,
) -> bool {
    let mut any_selected = false;
    for record in records {
        let child_selected = record
            .children()
            .is_some_and(|children| collect_check_states(children, selected, strictly, out));
        if selected.contains(record.key()) {
            out.insert(record.key(), RowCheckState::Checked);
            any_selected = true;
        } else if !strictly && child_selected {
            out.insert(record.key(), RowCheckState::Mixed);
            any_selected = true;
        }
    }
    any_selected
}

fn stored_array(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items.iter().filter_map(key_text).collect(),
        other => key_text(other).into_iter().collect(),
    }
}
