//! 高级筛选条件构建器的组件状态、草稿字段与交互事件处理。

use super::{FilterMode, TableState};
use crate::sdui::table::query::{FilterCondition, FilterMatch, FilterOp};
use serde_json::Value;
use std::collections::BTreeSet;

pub const KEY_FILTER_MODE: &str = "filter_mode";
pub const DRAFT_CONDITIONS_PREFIX: &str = "draft_fc_";
pub const DRAFT_FILTER_MATCH: &str = "draft_fm";
pub const FILTER_MODE: &str = "mode";
pub const FILTER_ADD_CONDITION: &str = "add_condition";
pub const FILTER_REMOVE_CONDITION: &str = "remove_condition";
pub const FILTER_CLEAR_CONDITIONS: &str = "clear_conditions";

impl TableState {
    pub const fn filter_mode(&self) -> FilterMode {
        self.filter_mode
    }

    pub fn set_filter_mode(&mut self, mode: FilterMode) {
        self.filter_mode = mode;
    }

    pub fn draft_conditions(&self) -> Option<&[FilterCondition]> {
        self.draft_conditions.as_deref()
    }

    /// 供构建器渲染的条件列表：存在草稿时读草稿，否则回落到当前查询已生效的条件。
    pub fn effective_conditions(&self) -> &[FilterCondition] {
        self.draft_conditions
            .as_deref()
            .unwrap_or_else(|| self.query.conditions())
    }

    pub const fn draft_filter_match(&self) -> Option<FilterMatch> {
        self.draft_filter_match
    }

    pub fn effective_filter_match(&self) -> FilterMatch {
        self.draft_filter_match
            .unwrap_or_else(|| self.query.filter_match())
    }

    pub fn has_condition_drafts(&self) -> bool {
        self.draft_conditions.is_some() || self.draft_filter_match.is_some()
    }

    pub fn filter_mode_target(&self) -> String {
        self.field_target(KEY_FILTER_MODE)
    }

    pub fn draft_filter_match_path(&self) -> String {
        self.field_path(DRAFT_FILTER_MATCH)
    }

    pub fn draft_filter_match_target(&self) -> String {
        self.field_target(DRAFT_FILTER_MATCH)
    }

    pub fn draft_condition_field_target(&self, index: usize) -> String {
        self.field_target(&format!("{DRAFT_CONDITIONS_PREFIX}{index}_field"))
    }

    pub fn draft_condition_op_target(&self, index: usize) -> String {
        self.field_target(&format!("{DRAFT_CONDITIONS_PREFIX}{index}_op"))
    }

    pub fn draft_condition_val_target(&self, index: usize) -> String {
        self.field_target(&format!("{DRAFT_CONDITIONS_PREFIX}{index}_val"))
    }

    pub fn draft_condition_to_target(&self, index: usize) -> String {
        self.field_target(&format!("{DRAFT_CONDITIONS_PREFIX}{index}_to"))
    }

    pub(super) fn reset_condition_draft_state(&mut self) {
        self.draft_conditions = None;
        self.draft_filter_match = None;
        if !self.query.conditions().is_empty() {
            self.filter_mode = FilterMode::Advanced;
        }
    }

    pub(super) fn submit_condition_drafts(&mut self) {
        if let Some(conditions) = self.draft_conditions.take() {
            let count = conditions.len();
            let valid: Vec<FilterCondition> = conditions
                .into_iter()
                .filter(|condition| {
                    self.capabilities()
                        .allows_advanced_filter(&condition.field, condition.op)
                        && condition.is_effective()
                })
                .take(self.capabilities().max_filter_conditions())
                .collect();
            self.query.set_conditions(valid);
            self.forget_condition_draft_fields(count);
        }
        if let Some(filter_match) = self.draft_filter_match.take() {
            if self.capabilities().allows_filter_or() {
                self.query.set_filter_match(filter_match);
            }
            self.pending_writes
                .push((self.draft_filter_match_path(), Value::Null));
        }
    }

    pub(super) fn reset_condition_drafts(&mut self) {
        if let Some(conditions) = self.draft_conditions.take() {
            self.forget_condition_draft_fields(conditions.len());
        }
        if self.draft_filter_match.take().is_some() {
            self.pending_writes
                .push((self.draft_filter_match_path(), Value::Null));
        }
        self.query
            .set_conditions(self.defaults.conditions().to_vec());
        self.query
            .set_filter_match(self.defaults.filter_match());
    }

    pub(super) fn apply_filter_rule_key(&mut self, key: &str, value: &Value) -> bool {
        if key == KEY_FILTER_MODE {
            if let Some(mode) = FilterMode::parse(&value_text(value)) {
                self.filter_mode = mode;
            }
            return true;
        }
        if key == DRAFT_FILTER_MATCH {
            if self.capabilities().allows_filter_or() {
                if let Some(filter_match) = FilterMatch::parse(&value_text(value)) {
                    self.draft_filter_match = Some(filter_match);
                }
            }
            return true;
        }
        let Some(rest) = key.strip_prefix(DRAFT_CONDITIONS_PREFIX) else {
            return false;
        };
        let Some((idx_str, suffix)) = rest.split_once('_') else {
            return false;
        };
        let Ok(index) = idx_str.parse::<usize>() else {
            return false;
        };
        if !matches!(suffix, "field" | "op" | "val" | "to") {
            return false;
        }
        self.apply_condition_field_edit(index, suffix, value);
        true
    }

    pub(super) fn apply_filter_rules_call(&mut self, params: &[Value]) -> bool {
        match params.first().and_then(Value::as_str) {
            Some(FILTER_MODE) => {
                if let Some(mode) = params
                    .get(1)
                    .and_then(Value::as_str)
                    .and_then(FilterMode::parse)
                {
                    self.filter_mode = mode;
                }
                true
            }
            Some(FILTER_ADD_CONDITION) => {
                self.add_draft_condition(params.get(1).and_then(Value::as_str));
                true
            }
            Some(FILTER_REMOVE_CONDITION) => {
                if let Some(index) = params.get(1).and_then(parse_index) {
                    let draft = self
                        .draft_conditions
                        .get_or_insert_with(|| self.query.conditions().to_vec());
                    if index < draft.len() {
                        draft.remove(index);
                    }
                }
                true
            }
            Some(FILTER_CLEAR_CONDITIONS) => {
                self.draft_conditions = Some(Vec::new());
                self.draft_filter_match = Some(FilterMatch::All);
                true
            }
            _ => false,
        }
    }

    fn apply_condition_field_edit(&mut self, index: usize, suffix: &str, value: &Value) {
        let max = self.capabilities().max_filter_conditions();
        match suffix {
            "field" => self.edit_draft_field(index, max, &value_text(value)),
            "op" => self.edit_draft_op(index, &value_text(value)),
            "val" => {
                let draft = self
                    .draft_conditions
                    .get_or_insert_with(|| self.query.conditions().to_vec());
                if let Some(condition) = draft.get_mut(index) {
                    condition.value = normalize_draft_value(value);
                }
            }
            "to" => {
                let draft = self
                    .draft_conditions
                    .get_or_insert_with(|| self.query.conditions().to_vec());
                if let Some(condition) = draft.get_mut(index) {
                    condition.value_to = normalize_draft_value(value);
                }
            }
            _ => {}
        }
    }

    fn edit_draft_field(&mut self, index: usize, max: usize, new_field: &str) {
        let Some(ops) = self.capabilities().allowed_filter_ops(new_field).cloned() else {
            return;
        };
        let draft = self
            .draft_conditions
            .get_or_insert_with(|| self.query.conditions().to_vec());
        if index == draft.len() && index < max {
            draft.push(FilterCondition::new(new_field, default_op(&ops)));
            return;
        }
        let Some(condition) = draft.get_mut(index) else {
            return;
        };
        if condition.field != new_field {
            let next_op = if ops.contains(&condition.op) {
                condition.op
            } else {
                default_op(&ops)
            };
            *condition = FilterCondition::new(new_field, next_op);
        }
    }

    fn edit_draft_op(&mut self, index: usize, raw_op: &str) {
        let Some(next_op) = FilterOp::parse(raw_op) else {
            return;
        };
        let Some(field) = self
            .draft_conditions
            .get_or_insert_with(|| self.query.conditions().to_vec())
            .get(index)
            .map(|condition| condition.field.clone())
        else {
            return;
        };
        if !self.capabilities().allows_advanced_filter(&field, next_op) {
            return;
        }
        if let Some(condition) = self
            .draft_conditions
            .as_mut()
            .and_then(|draft| draft.get_mut(index))
        {
            let _ = std::mem::replace(&mut condition.op, next_op);
            if !next_op.requires_value() {
                condition.value = None;
                condition.value_to = None;
            } else if !next_op.requires_range() {
                condition.value_to = None;
            }
        }
    }

    fn add_draft_condition(&mut self, preferred_field: Option<&str>) {
        let max = self.capabilities().max_filter_conditions();
        let picked = preferred_field
            .and_then(|field| {
                self.capabilities()
                    .allowed_filter_ops(field)
                    .filter(|ops| !ops.is_empty())
                    .map(|ops| (field.to_string(), ops.clone()))
            })
            .or_else(|| {
                self.capabilities()
                    .advanced_filter_fields()
                    .iter()
                    .find(|(_, ops)| !ops.is_empty())
                    .map(|(field, ops)| (field.clone(), ops.clone()))
            });
        let Some((field, ops)) = picked else {
            return;
        };
        let draft = self
            .draft_conditions
            .get_or_insert_with(|| self.query.conditions().to_vec());
        if draft.len() < max {
            draft.push(FilterCondition::new(field, default_op(&ops)));
        }
    }

    fn forget_condition_draft_fields(&mut self, count: usize) {
        for index in 0..count {
            for suffix in ["field", "op", "val", "to"] {
                let path = self.field_path(&format!("{DRAFT_CONDITIONS_PREFIX}{index}_{suffix}"));
                self.pending_writes.push((path, Value::Null));
            }
        }
    }
}

fn default_op(ops: &BTreeSet<FilterOp>) -> FilterOp {
    if ops.contains(&FilterOp::Eq) {
        FilterOp::Eq
    } else {
        *ops.iter().next().unwrap_or(&FilterOp::Eq)
    }
}

fn normalize_draft_value(value: &Value) -> Option<Value> {
    match value {
        Value::Null => None,
        Value::String(text) if text.is_empty() => None,
        Value::Array(items) if items.is_empty() => None,
        other => Some(other.clone()),
    }
}

fn value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn parse_index(value: &Value) -> Option<usize> {
    match value {
        Value::Number(number) => number.as_u64().and_then(|n| usize::try_from(n).ok()),
        Value::String(text) => text.trim().parse::<usize>().ok(),
        _ => None,
    }
}
