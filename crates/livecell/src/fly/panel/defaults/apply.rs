//! 把面板默认值合并进表格查询与提交的表单文本。

use super::{PaginationMode, PanelDefaults, PanelTableDensity};
use crate::sdui::table::{TableCapabilities, TableQuery, DEFAULT_PER_PAGE};
use serde_json::Value;

impl PanelDefaults {
    fn apply_non_sort(&self, mut query: TableQuery) -> TableQuery {
        let per_page = u32::from(self.per_page);
        if query.per_page() == DEFAULT_PER_PAGE && per_page != DEFAULT_PER_PAGE {
            query = query.with_per_page(per_page);
        }
        if self.pagination_mode == PaginationMode::Cursor && !query.uses_cursor() {
            query = query.cursor_pagination();
        }
        if query.density().is_none() && self.table_density != PanelTableDensity::Comfortable {
            query = query.with_density(self.table_density.to_table_density());
        }
        query
    }

    /// 将全局默认值合并到未显式覆盖的 `TableQuery` 字段上：不覆盖已显式设置的 `per_page`、排序与密度，也不覆盖显式禁用默认排序的查询。
    pub fn apply_to_table_query(&self, query: TableQuery) -> TableQuery {
        let mut query = self.apply_non_sort(query);
        if query.sorts().is_empty() && !query.is_default_sort_disabled() {
            if let Some(sort) = &self.default_sort {
                query = query.with_sort(sort.clone());
            }
        }
        query
    }

    /// 按表格能力白名单合并全局默认值：仅在目标列声明了 `sortable()` 且查询未显式覆写或禁用排序时注入 `default_sort`，避免无该列的资源触发后端拒绝。
    pub fn apply_to_table_query_for_capabilities(
        &self,
        query: TableQuery,
        capabilities: &TableCapabilities,
    ) -> TableQuery {
        let mut query = self.apply_non_sort(query);
        if query.sorts().is_empty() && !query.is_default_sort_disabled() {
            if let Some(sort) = &self.default_sort {
                if capabilities.allows_sort(sort.column()) {
                    query = query.with_sort(sort.clone());
                }
            }
        }
        query
    }

    /// 按 `trim_text_inputs` 开关规范化单个字符串输入。
    pub fn normalize_text<'a>(&self, input: &'a str) -> &'a str {
        if self.trim_text_inputs {
            input.trim()
        } else {
            input
        }
    }

    /// 按 `trim_text_inputs` 开关递归规范化表单 JSON 载荷中的字符串值。
    pub fn normalize_json_text(&self, value: &mut Value) {
        if !self.trim_text_inputs {
            return;
        }
        match value {
            Value::String(text) => {
                let trimmed = text.trim();
                if trimmed.len() != text.len() {
                    *text = trimmed.to_owned();
                }
            }
            Value::Array(items) => {
                for item in items {
                    self.normalize_json_text(item);
                }
            }
            // 富文本文档里的空格是正文：裁掉会粘连词语，只含空格的文字节点还会变成不合规的空串。
            Value::Object(map)
                if map.get("type").and_then(Value::as_str) == Some("doc")
                    && map.get("content").is_some_and(Value::is_array) => {}
            Value::Object(map) => {
                for item in map.values_mut() {
                    self.normalize_json_text(item);
                }
            }
            _ => {}
        }
    }
}
