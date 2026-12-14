//! 排序事件处理：支持单列三态切换、Shift+点击多列组合排序与排序数组写入。

use super::TableState;
use crate::sdui::table::query::{SortDirection, TableSort};
use serde_json::Value;

impl TableState {
    /// 没有显式排序时用哪一列；空白列名会被忽略。必须在 `read_location` 之前调用。
    pub fn default_sort(mut self, column: impl Into<String>, direction: SortDirection) -> Self {
        let column = column.into();
        if column.trim().is_empty() {
            return self;
        }
        let sort = TableSort::new(column, direction);
        self.defaults.set_sort(Some(sort.clone()));
        self.query.set_sort(Some(sort));
        self
    }

    /// 默认按指定列升序排列。
    pub fn default_sort_asc(self, column: impl Into<String>) -> Self {
        self.default_sort(column, SortDirection::Ascending)
    }

    /// 默认按指定列降序排列。
    pub fn default_sort_desc(self, column: impl Into<String>) -> Self {
        self.default_sort(column, SortDirection::Descending)
    }

    /// 配置多列默认排序键；空集合会清空默认排序。必须在 `read_location` 之前调用。
    pub fn default_sorts(mut self, sorts: impl IntoIterator<Item = TableSort>) -> Self {
        let sorts: Vec<TableSort> = sorts.into_iter().collect();
        self.defaults.set_sorts(sorts.clone());
        self.query.set_sorts(sorts);
        self
    }

    /// 显式关闭默认排序，并阻止外层 `PanelDefaults` 自动补入默认排序。
    pub fn without_default_sort(mut self) -> Self {
        self.defaults = self.defaults.without_default_sort();
        self.query = self.query.without_default_sort();
        self
    }

    /// 列头回传列名做单列切换，传入 `{"$multi": "<列>"}` 或数组时做多列组合排序。
    pub(super) fn apply_sort(&mut self, value: &Value) {
        match value {
            Value::Object(map) => {
                let multi = map.contains_key("$multi")
                    || map.get("multi").and_then(Value::as_bool) == Some(true);
                let column = map
                    .get("$multi")
                    .or_else(|| map.get("column"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default();
                if column.is_empty() || !self.capabilities().allows_sort_in(column, &self.defaults)
                {
                    return;
                }
                if multi {
                    self.query
                        .toggle_multi_sort_with_defaults(column, &self.defaults);
                } else {
                    self.query.toggle_sort_with_defaults(column, &self.defaults);
                }
            }
            Value::Array(items) => {
                if items.is_empty() {
                    self.query.set_sorts(Vec::new());
                    self.query.sync_default_sort_disabled(&self.defaults);
                    return;
                }
                let sorts: Vec<TableSort> = items
                    .iter()
                    .filter_map(parse_wire_sort)
                    .filter(|sort| {
                        self.capabilities()
                            .allows_sort_in(sort.column(), &self.defaults)
                    })
                    .collect();
                // 全部列未授权或无效时保留现有排序，避免非法输入把已生效排序静默清掉。
                if !sorts.is_empty() {
                    self.query.set_sorts(sorts);
                }
            }
            _ => {
                let column = match value {
                    Value::String(text) => text.trim().to_string(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                };
                if column.is_empty() {
                    self.query.set_sort(None);
                    self.query.sync_default_sort_disabled(&self.defaults);
                } else if self.capabilities().allows_sort_in(&column, &self.defaults) {
                    self.query
                        .toggle_sort_with_defaults(&column, &self.defaults);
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
        let Some(current) = self.query.sorts().first() else {
            return;
        };
        if current.direction() == direction {
            return;
        }
        let mut sorts = self.query.sorts().to_vec();
        sorts[0] = TableSort::new(current.column(), direction);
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
