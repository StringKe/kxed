//! 状态与 field store 之间的两条通道：新实例从 store 读回集合（`adopt`），事件应用后把集合写回
//! （`write_back`）。浏览器写进来的任何集合都先过滤成树里存在的 id，再按模式规范化。

use super::{TreeState, KEY_CHECKED, KEY_EXPANDED, KEY_SEARCH, KEY_SELECTED};
use crate::tree::check::{conduct_index, strategy_values, ShowChecked, TreeCheckState};
use crate::tree::index::TreeIndex;
use crate::EventContext;
use serde_json::Value;
use std::collections::BTreeSet;

/// 搜索词上限，超出部分丢弃，避免把任意长的串带进每一次过滤。
pub(crate) const MAX_SEARCH_CHARS: usize = 256;

/// TreeSelect 的取值形态：单选写字符串，多选与勾选写数组。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ValueMode {
    Single,
    Multiple,
    Checked(ShowChecked),
}

/// 把树的选择或勾选绑定到一个字段路径：字段值是唯一真源，树的集合按它读回。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ValueBinding {
    pub path: String,
    pub mode: ValueMode,
}

/// 一次渲染看到的状态。
pub(crate) struct TreeView {
    pub expanded: BTreeSet<String>,
    pub selected: BTreeSet<String>,
    pub check: TreeCheckState,
    pub search: String,
}

impl TreeState {
    /// 渲染用的视图。实例还没从 store 读回过状态时（重挂后的首帧）按 store 取，之后按自身状态。
    pub(crate) fn view<'v>(
        &self,
        lookup: impl Fn(&str) -> Option<&'v Value>,
        binding: Option<&ValueBinding>,
    ) -> TreeView {
        let mut state = self.clone();
        state.adopt(lookup, binding);
        let index = TreeIndex::new(&state.nodes);
        TreeView {
            expanded: index
                .known(state.expanded.iter().cloned())
                .into_iter()
                .collect(),
            selected: index
                .known(state.selected.iter().cloned())
                .into_iter()
                .collect(),
            check: state.check_state(&index),
            search: state.search,
        }
    }

    /// 只在实例第一次处理事件或渲染时读回展开、选择、勾选与搜索词；绑定字段的值每次都读，
    /// 表单重置这类对字段的直接写入因此立即反映到树上。
    pub(crate) fn adopt<'v>(
        &mut self,
        lookup: impl Fn(&str) -> Option<&'v Value>,
        binding: Option<&ValueBinding>,
    ) {
        let index = TreeIndex::new(&self.nodes);
        if !self.adopted {
            self.adopted = true;
            if let Some(ids) = lookup(&self.field_path(KEY_EXPANDED)).and_then(ids) {
                self.expanded = index.known(ids).into_iter().collect();
            }
            if binding.is_none() {
                if let Some(ids) = lookup(&self.field_path(KEY_SELECTED)).and_then(ids) {
                    self.selected = self.accept_selected(&index, ids);
                }
                if let Some(ids) = lookup(&self.field_path(KEY_CHECKED)).and_then(ids) {
                    self.checked = self.accept_checked(&index, ids);
                }
            }
            if let Some(Value::String(search)) = lookup(&self.field_path(KEY_SEARCH)) {
                self.search = search.chars().take(MAX_SEARCH_CHARS).collect();
            }
        }
        if let Some(binding) = binding {
            if let Some(value) = lookup(&binding.path) {
                self.accept_value(&index, value, binding.mode);
            }
        }
    }

    /// 把字段值读成树的选择或勾选，只接受树里存在的 id。
    pub(crate) fn accept_value(&mut self, index: &TreeIndex, value: &Value, mode: ValueMode) {
        let values = ids(value).unwrap_or_default();
        match mode {
            ValueMode::Checked(_) => self.checked = self.accept_checked(index, values),
            ValueMode::Single | ValueMode::Multiple => {
                self.selected = self.accept_selected(index, values)
            }
        }
    }

    /// 浏览器给出的选择：只留存在且可用的节点，已经在集合里的禁用节点保留（用户改不了它）；单选只留第一个。
    pub(crate) fn accept_selected(
        &self,
        index: &TreeIndex,
        values: Vec<String>,
    ) -> BTreeSet<String> {
        if !self.selectable {
            return BTreeSet::new();
        }
        let valid = index
            .known(values)
            .into_iter()
            .filter(|id| !index.is_disabled(id) || self.selected.contains(id));
        if self.multiple {
            valid.collect()
        } else {
            valid.take(1).collect()
        }
    }

    pub(crate) fn accept_checked(
        &self,
        index: &TreeIndex,
        values: Vec<String>,
    ) -> BTreeSet<String> {
        if !self.checkable {
            return BTreeSet::new();
        }
        let valid = index
            .known(values)
            .into_iter()
            .filter(|id| !index.is_disabled(id) || self.checked.contains(id));
        if self.check_strictly {
            valid.collect()
        } else {
            conduct_index(index, valid).checked
        }
    }

    /// 字段值：单选是字符串或 null，多选是先序数组，勾选按回显策略折叠。
    pub(crate) fn value(&self, index: &TreeIndex, mode: ValueMode) -> Value {
        let selected = index.known(self.selected.iter().cloned());
        match mode {
            ValueMode::Single => selected.into_iter().next().map_or(Value::Null, Value::from),
            ValueMode::Multiple => Value::from(selected),
            ValueMode::Checked(strategy) => Value::from(strategy_values(
                index,
                &self.check_state(index).checked,
                strategy,
            )),
        }
    }

    /// 把当前集合写回 store。应用在事件里直接改了状态（例如接受拖拽）之后调用它。
    pub fn sync(&self, context: &mut EventContext<'_>) {
        self.write_back(context, None);
    }

    pub(crate) fn write_back(
        &self,
        context: &mut EventContext<'_>,
        binding: Option<&ValueBinding>,
    ) {
        let index = TreeIndex::new(&self.nodes);
        context.write_field(
            self.field_path(KEY_EXPANDED),
            Value::from(index.known(self.expanded.iter().cloned())),
        );
        match binding {
            Some(binding) => {
                context.write_field(binding.path.clone(), self.value(&index, binding.mode))
            }
            None => {
                context.write_field(
                    self.field_path(KEY_SELECTED),
                    Value::from(index.known(self.selected.iter().cloned())),
                );
                let checked = self.check_state(&index).checked;
                context.write_field(
                    self.field_path(KEY_CHECKED),
                    Value::from(index.known(checked)),
                );
            }
        }
    }
}

/// 数组里的字符串与数字 id；单个标量按一个元素处理，null 是空集合，其余形状不是 id 集合。
pub(crate) fn ids(value: &Value) -> Option<Vec<String>> {
    match value {
        Value::Array(items) => Some(items.iter().filter_map(id_text).collect()),
        Value::Null => Some(Vec::new()),
        other => id_text(other).map(|id| vec![id]),
    }
}

pub(crate) fn id_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}
