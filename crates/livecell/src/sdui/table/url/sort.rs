//! 单列与多列排序的 URL 编解码：单列保持 `sort=<col>&dir=<asc|desc>` 兼容写法，多列写成 `sort=col1:asc,col2:desc`。

use super::codec::pair;
use super::{TableUrl, KEY_CURSOR, KEY_DIRECTION, KEY_PAGE, KEY_SEARCH, KEY_SORT};
use crate::sdui::table::query::{SortDirection, TableQuery, TableSort};
use kxed_utils::codec::encode_url_component;
use std::collections::BTreeMap;

/// 表头排序链接预计算模板：渲染整张表头时只解析一次 `location_query` 与非排序维度，按列零克隆拼装链接。
pub(crate) struct SortUrlTemplate {
    path: String,
    before_sort: String,
    after_sort_reset: String,
    after_sort_same: String,
    sort_key_encoded: String,
    dir_key_encoded: String,
}

impl SortUrlTemplate {
    pub(crate) fn sort_url(
        &self,
        query: &TableQuery,
        defaults: &TableQuery,
        column: &str,
    ) -> String {
        let next = query.next_sorts_with_defaults(column, defaults);
        self.format_for(query, defaults, &next)
    }

    pub(crate) fn multi_sort_url(
        &self,
        query: &TableQuery,
        defaults: &TableQuery,
        column: &str,
    ) -> String {
        let next = query.next_multi_sorts_with_defaults(column, defaults);
        self.format_for(query, defaults, &next)
    }

    fn format_for(
        &self,
        query: &TableQuery,
        defaults: &TableQuery,
        next_sorts: &[TableSort],
    ) -> String {
        let after = if next_sorts == query.sorts() {
            &self.after_sort_same
        } else {
            &self.after_sort_reset
        };
        let sort_segment = (next_sorts != defaults.sorts()).then(|| {
            encode_sort_segment(&self.sort_key_encoded, &self.dir_key_encoded, next_sorts)
        });
        let sort_str = sort_segment.as_deref().unwrap_or("");
        let query_len = self.before_sort.len() + sort_str.len() + after.len() + 2;
        if self.before_sort.is_empty() && sort_str.is_empty() && after.is_empty() {
            return self.path.clone();
        }
        let mut out = String::with_capacity(self.path.len() + 1 + query_len);
        out.push_str(&self.path);
        out.push('?');
        for part in [self.before_sort.as_str(), sort_str, after.as_str()] {
            if part.is_empty() {
                continue;
            }
            if !out.ends_with('?') {
                out.push('&');
            }
            out.push_str(part);
        }
        out
    }
}

impl TableUrl {
    pub(crate) fn sort_url_template(
        &self,
        path: &str,
        existing: &str,
        query: &TableQuery,
        defaults: &TableQuery,
    ) -> SortUrlTemplate {
        let mut before = self.preserved_external_pairs(existing);
        if query.search() != defaults.search() {
            before.push(pair(&self.key(KEY_SEARCH), query.search()));
        }
        let after_base = self.non_sort_after_pairs(query, defaults);
        let mut after_reset = after_base.clone();
        let mut after_same = after_base;
        if query.uses_cursor() {
            if defaults.cursor().is_some() {
                after_reset.push(pair(&self.key(KEY_CURSOR), ""));
            }
            if query.cursor() != defaults.cursor() {
                after_same.push(pair(
                    &self.key(KEY_CURSOR),
                    query.cursor().unwrap_or_default(),
                ));
            }
        } else {
            if defaults.uses_cursor() || defaults.page() != 1 {
                after_reset.push(pair(&self.key(KEY_PAGE), "1"));
            }
            if defaults.uses_cursor() || query.page() != defaults.page() {
                after_same.push(pair(&self.key(KEY_PAGE), &query.page().to_string()));
            }
        }
        SortUrlTemplate {
            path: path.to_string(),
            before_sort: before.join("&"),
            after_sort_reset: after_reset.join("&"),
            after_sort_same: after_same.join("&"),
            sort_key_encoded: encode_url_component(&self.key(KEY_SORT)),
            dir_key_encoded: encode_url_component(&self.key(KEY_DIRECTION)),
        }
    }
    /// 解析 URL 里的排序参数；全部列均未授权时返回 `None` 以保留 defaults。
    pub(super) fn decode_sorts(
        &self,
        raw: &str,
        pairs: &BTreeMap<String, String>,
        defaults: &TableQuery,
    ) -> Option<Vec<TableSort>> {
        if raw.is_empty() {
            return Some(Vec::new());
        }
        if is_multi_spec(raw) {
            let sorts: Vec<TableSort> = raw
                .split(',')
                .filter_map(|item| parse_sort_token(item.trim()))
                .filter(|sort| self.capabilities.allows_sort_in(sort.column(), defaults))
                .collect();
            return (!sorts.is_empty()).then_some(sorts);
        }
        if !self.capabilities.allows_sort_in(raw, defaults) {
            return None;
        }
        let direction = self.decode_direction(pairs, KEY_DIRECTION);
        Some(vec![TableSort::new(raw, direction)])
    }

    pub(super) fn sort_pairs(&self, query: &TableQuery) -> Vec<String> {
        match query.sorts() {
            [] => vec![pair(&self.key(KEY_SORT), "")],
            [single] => vec![
                pair(&self.key(KEY_SORT), single.column()),
                pair(&self.key(KEY_DIRECTION), single.direction().as_str()),
            ],
            many => {
                let spec = many
                    .iter()
                    .map(|sort| format!("{}:{}", sort.column(), sort.direction().as_str()))
                    .collect::<Vec<_>>()
                    .join(",");
                vec![pair(&self.key(KEY_SORT), &spec)]
            }
        }
    }
}

fn encode_sort_segment(sort_key: &str, dir_key: &str, sorts: &[TableSort]) -> String {
    match sorts {
        [] => format!("{sort_key}="),
        [single] => format!(
            "{sort_key}={}&{dir_key}={}",
            encode_url_component(single.column()),
            single.direction().as_str()
        ),
        many => {
            let mut spec = String::with_capacity(many.len() * 16);
            for (index, sort) in many.iter().enumerate() {
                if index > 0 {
                    spec.push(',');
                }
                spec.push_str(sort.column());
                spec.push(':');
                spec.push_str(sort.direction().as_str());
            }
            format!("{sort_key}={}", encode_url_component(&spec))
        }
    }
}

fn is_multi_spec(raw: &str) -> bool {
    raw.contains(',')
        || raw
            .rsplit_once(':')
            .is_some_and(|(col, dir)| !col.is_empty() && SortDirection::parse(dir).is_some())
}

fn parse_sort_token(token: &str) -> Option<TableSort> {
    if token.is_empty() {
        return None;
    }
    if let Some((column, dir)) = token.rsplit_once(':') {
        if let Some(direction) = SortDirection::parse(dir) {
            let column = column.trim();
            return (!column.is_empty()).then(|| TableSort::new(column, direction));
        }
    }
    Some(TableSort::ascending(token))
}
