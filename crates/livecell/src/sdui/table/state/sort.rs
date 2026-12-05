//! 排序事件处理：支持单列三态切换、Shift+点击多列组合排序与排序数组写入。

use super::TableState;
use crate::sdui::table::query::{SortDirection, TableSort};
use serde_json::Value;

impl TableState {
    /// 列头回传列名做单列三态循环，传入 `{"$multi": "<列>"}` 或数组时做多列组合排序。
    pub(super) fn apply_sort(&mut self, value: &Value) {
        match value {
            Value::Object(map) => {
                let multi = map.contains_key("$multi")
                    || map.get("multi").and_then(Value::as_bool) == Some(true);
                let column = map
                    .get("$multi")
                    .or_else(|| map.get("column"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if column.is_empty() || !self.capabilities().allows_sort_in(column, &self.defaults)
                {
                    return;
                }
                if multi {
                    self.query.toggle_multi_sort(column);
                } else {
                    self.query.toggle_sort(column);
                }
            }
            Value::Array(items) => {
                let sorts: Vec<TableSort> = items
                    .iter()
                    .filter_map(parse_wire_sort)
                    .filter(|sort| {
                        self.capabilities()
                            .allows_sort_in(sort.column(), &self.defaults)
                    })
                    .collect();
                self.query.set_sorts(sorts);
            }
            _ => {
                let column = match value {
                    Value::String(text) => text.clone(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                };
                if column.is_empty() {
                    self.query.set_sort(None);
                } else if self.capabilities().allows_sort_in(&column, &self.defaults) {
                    self.query.toggle_sort(&column);
                }
            }
        }
    }

    pub(super) fn apply_direction(&mut self, value: &Value) {
        let raw = match value {
            Value::String(text) => text.as_str(),
            _ => return,
        };
        let Some(direction) = SortDirection::parse(raw) else {
            return;
        };
        let mut sorts = self.query.sorts().to_vec();
        let Some(first) = sorts.first_mut() else {
            return;
        };
        *first = TableSort::new(first.column(), direction);
        self.query.set_sorts(sorts);
    }
}

fn parse_wire_sort(value: &Value) -> Option<TableSort> {
    match value {
        Value::Object(map) => {
            let column = map.get("column")?.as_str()?.trim();
            if column.is_empty() {
                return None;
            }
            let dir = map
                .get("direction")
                .and_then(Value::as_str)
                .and_then(SortDirection::parse)
                .unwrap_or(SortDirection::Ascending);
            Some(TableSort::new(column, dir))
        }
        Value::String(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return None;
            }
            if let Some((column, dir)) = trimmed.rsplit_once(':') {
                if let Some(direction) = SortDirection::parse(dir) {
                    return (!column.trim().is_empty())
                        .then(|| TableSort::new(column.trim(), direction));
                }
            }
            Some(TableSort::ascending(trimmed))
        }
        _ => None,
    }
}
