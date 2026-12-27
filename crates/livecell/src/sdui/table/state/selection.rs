//! 树形勾选的父子联动。浏览器只发 `{"$toggle": key}`，联动在服务端按应用时已经取回的树计算：
//! 勾选父行带上全部后代，子行全部勾中时父行随之勾中，取消任一节点同时取消它的全部祖先。
//! `check_strictly` 关闭联动，每个节点独立勾选。

use super::TableState;
use super::expansion::{SET_TOGGLE, key_text};
#[cfg(feature = "fly")]
use crate::sdui::EventCtx;
use crate::sdui::table::records::{Record, tree};
use fnv::{FnvHashMap, FnvHashSet};
use serde_json::Value;
use std::collections::{BTreeSet, HashSet};

/// 一个勾选框的三态。`Mixed` 表示自身未选而有后代被选，渲染成 indeterminate。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowCheckState {
    Checked,
    Mixed,
    Unchecked,
}

/// 一次整树遍历产出的勾选与可见行统计，供表头全选、批量操作条与表体行渲染共用。
pub(crate) struct SelectionSummary<'a> {
    pub check_states: FnvHashMap<&'a str, RowCheckState>,
    pub loaded_count: usize,
    pub visible_rows: usize,
    pub all_selected: bool,
    pub any_selected: bool,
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

    /// 一次自底向上遍历计算全部已取回行的勾选态、已加载总行数与当前展开可见行数。
    pub(crate) fn selection_summary<'a>(&'a self, selected: &[String]) -> SelectionSummary<'a> {
        let mut loaded_count = 0usize;
        let mut visible_rows = 0usize;
        if selected.is_empty() {
            count_tree_rows(
                self,
                self.records(),
                0,
                true,
                &mut loaded_count,
                &mut visible_rows,
            );
            return SelectionSummary {
                check_states: FnvHashMap::default(),
                loaded_count,
                visible_rows,
                all_selected: false,
                any_selected: false,
            };
        }
        let mut selected_set =
            FnvHashSet::with_capacity_and_hasher(selected.len(), Default::default());
        for key in selected {
            selected_set.insert(key.as_str());
        }
        let mut check_states = FnvHashMap::with_capacity_and_hasher(
            selected.len().saturating_mul(2),
            Default::default(),
        );
        let mut checked_count = 0usize;
        collect_selection_summary(
            self,
            self.records(),
            0,
            true,
            &selected_set,
            self.check_strictly,
            &mut check_states,
            &mut loaded_count,
            &mut visible_rows,
            &mut checked_count,
        );
        SelectionSummary {
            check_states,
            loaded_count,
            visible_rows,
            all_selected: loaded_count > 0 && checked_count == loaded_count,
            any_selected: checked_count > 0,
        }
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

    /// 批量动作执行、列表重新取数之后只留下 `keys` 里仍在表中的勾选，同时改写重挂会回放的字段值。没有勾选过时不在快照里新增字段。
    #[cfg(feature = "fly")]
    pub(crate) fn retain_selection(&mut self, keys: &[String], ctx: &mut EventCtx<'_>) {
        let loaded = self.loaded_keys();
        let kept: Vec<String> = keys
            .iter()
            .filter(|key| loaded.contains(key))
            .cloned()
            .collect();
        self.selection_stale = kept.is_empty();
        self.selected_page = None;
        self.selection_base.clone_from(&kept);
        let path = self.selected_path();
        if crate::store::get_path(ctx.field_store(), &path).is_some() {
            ctx.write_field(path, Value::from(kept));
        }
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

const MAX_TREE_DEPTH: usize = 32;

fn count_tree_rows(
    state: &TableState,
    records: &[Record],
    depth: usize,
    visible: bool,
    loaded_count: &mut usize,
    visible_rows: &mut usize,
) {
    for record in records {
        *loaded_count += 1;
        if visible {
            *visible_rows += 1;
            if state.is_detail_open(record.key()) {
                *visible_rows += 1;
            }
        }
        if let Some(children) = record.children() {
            let child_visible =
                visible && depth < MAX_TREE_DEPTH && state.is_record_expanded(record);
            count_tree_rows(
                state,
                children,
                depth + 1,
                child_visible,
                loaded_count,
                visible_rows,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_selection_summary<'a>(
    state: &TableState,
    records: &'a [Record],
    depth: usize,
    visible: bool,
    selected: &FnvHashSet<&str>,
    strictly: bool,
    out: &mut FnvHashMap<&'a str, RowCheckState>,
    loaded_count: &mut usize,
    visible_rows: &mut usize,
    checked_count: &mut usize,
) -> bool {
    let mut any_selected = false;
    for record in records {
        *loaded_count += 1;
        if visible {
            *visible_rows += 1;
            if state.is_detail_open(record.key()) {
                *visible_rows += 1;
            }
        }
        let child_selected = record.children().is_some_and(|children| {
            let child_visible =
                visible && depth < MAX_TREE_DEPTH && state.is_record_expanded(record);
            collect_selection_summary(
                state,
                children,
                depth + 1,
                child_visible,
                selected,
                strictly,
                out,
                loaded_count,
                visible_rows,
                checked_count,
            )
        });
        if selected.contains(record.key()) {
            out.insert(record.key(), RowCheckState::Checked);
            *checked_count += 1;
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
