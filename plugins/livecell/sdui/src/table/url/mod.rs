//! 查询状态与 URL query string 的双向转换。可分享、可回退、可粘贴的状态进 URL，
//! 表格因此在浏览器前进后退与换进程重挂之后仍然停在同一页。

mod codec;

pub(crate) use codec::{decode_filter_value, element_shape};

use super::query::{SortDirection, TableCapabilities, TableGroup, TableQuery, TableSort};
use codec::{decode_component, encode_filter_value, key_of, pair, parse_pairs, raw_pairs};
use std::collections::{BTreeMap, BTreeSet};

pub const KEY_SEARCH: &str = "search";
pub const KEY_SORT: &str = "sort";
pub const KEY_DIRECTION: &str = "dir";
pub const KEY_GROUP: &str = "group";
pub const KEY_GROUP_DIRECTION: &str = "group_dir";
pub const KEY_COLUMNS: &str = "cols";
pub const KEY_PAGE: &str = "page";
pub const KEY_CURSOR: &str = "cursor";
pub const KEY_PER_PAGE: &str = "per_page";

/// 筛选键的命名空间。有了它，名叫 `page` 的筛选也不会顶掉页码键。
pub const FILTER_PREFIX: &str = "f_";

/// 单列搜索键的命名空间，与筛选各占一段前缀。
pub const SEARCH_PREFIX: &str = "s_";

/// 一张表在 URL 里占用的键。多张表同页时用表名做前缀隔开，
/// 表名必须是 URL 与 field path 都安全的普通标识符。
#[derive(Clone, Debug)]
pub struct TableUrl {
    table: String,
    prefix: String,
    capabilities: TableCapabilities,
}

impl TableUrl {
    /// 新建时不开放任何搜索、排序、分组与筛选键，`with_capabilities` 按表格声明放行。
    pub fn new(table: impl Into<String>) -> Self {
        let table = table.into();
        let prefix = if table.is_empty() {
            String::new()
        } else {
            format!("{table}_")
        };
        Self {
            table,
            prefix,
            capabilities: TableCapabilities::new(),
        }
    }

    pub fn with_capabilities(mut self, capabilities: TableCapabilities) -> Self {
        self.capabilities = capabilities;
        self
    }

    pub const fn capabilities(&self) -> &TableCapabilities {
        &self.capabilities
    }

    pub fn table(&self) -> &str {
        &self.table
    }

    /// 本表某个键的完整名字，例如 `users_page`。
    pub fn key(&self, name: &str) -> String {
        format!("{}{}", self.prefix, name)
    }

    /// 本表某个筛选的完整名字，例如 `users_f_status`。
    pub fn filter_key(&self, name: &str) -> String {
        format!("{}{}{}", self.prefix, FILTER_PREFIX, name)
    }

    /// 本表某一列搜索词的完整名字，例如 `users_s_email`。
    pub fn column_search_key(&self, column: &str) -> String {
        format!("{}{}{}", self.prefix, SEARCH_PREFIX, column)
    }

    /// 从 query string 重建查询：缺席的键与未声明的搜索、排序、分组、筛选键都沿用 defaults，
    /// 筛选值按 defaults 的 JSON 形状回解，空串表示清除。分页模式只由 defaults 决定：游标表
    /// 是为避开总数统计与深 offset，URL 页码不能把它切回页码模式，反之亦然。
    pub fn decode(&self, query: &str, defaults: &TableQuery) -> TableQuery {
        let pairs = parse_pairs(query);
        let mut result = defaults.clone();
        let allowed = &self.capabilities;
        if let Some(per_page) = pairs.get(&self.key(KEY_PER_PAGE)) {
            if let Ok(per_page) = per_page.parse::<u32>() {
                result.set_per_page(per_page);
            }
        }
        if let Some(search) = pairs.get(&self.key(KEY_SEARCH)) {
            if allowed.allows_global_search() {
                result.set_search(search.clone());
            }
        }
        if let Some(column) = pairs.get(&self.key(KEY_SORT)) {
            if column.is_empty() || allowed.allows_sort_in(column, defaults) {
                result.set_sort(self.decode_sort(column, &pairs));
            }
        }
        if let Some(column) = pairs.get(&self.key(KEY_GROUP)) {
            if column.is_empty() || allowed.allows_group_in(column, defaults) {
                result.set_group(self.decode_group(column, &pairs));
            }
        }
        if let Some(raw) = pairs.get(&self.key(KEY_COLUMNS)) {
            result.set_visible_columns(Some(split_list(raw)));
        }
        self.decode_column_searches(&pairs, defaults, &mut result);
        self.decode_filters(&pairs, defaults, &mut result);
        if defaults.uses_cursor() {
            let cursor = pairs
                .get(&self.key(KEY_CURSOR))
                .cloned()
                .or_else(|| defaults.cursor().map(str::to_string));
            result.set_cursor(cursor);
        } else {
            result.set_page(self.decode_page(&pairs, defaults));
        }
        result
    }

    /// 把本表的查询写回 query string：其他表与未知键按原顺序原样保留，
    /// 等于 defaults 的键不出现，被清掉的默认筛选写成空串。
    pub fn encode(&self, existing: &str, query: &TableQuery, defaults: &TableQuery) -> String {
        let mut parts: Vec<String> = raw_pairs(existing)
            .filter(|segment| !self.owns(&decode_component(key_of(segment))))
            .map(|segment| segment.to_string())
            .collect();
        parts.extend(self.own_pairs(query, defaults));
        parts.join("&")
    }

    fn owns(&self, key: &str) -> bool {
        let Some(name) = key.strip_prefix(self.prefix.as_str()) else {
            return false;
        };
        matches!(
            name,
            KEY_SEARCH
                | KEY_SORT
                | KEY_DIRECTION
                | KEY_GROUP
                | KEY_GROUP_DIRECTION
                | KEY_COLUMNS
                | KEY_PAGE
                | KEY_CURSOR
                | KEY_PER_PAGE
        ) || name.starts_with(FILTER_PREFIX)
            || name.starts_with(SEARCH_PREFIX)
    }

    fn filter_name<'a>(&self, key: &'a str) -> Option<&'a str> {
        key.strip_prefix(self.prefix.as_str())?
            .strip_prefix(FILTER_PREFIX)
    }

    fn column_search_name<'a>(&self, key: &'a str) -> Option<&'a str> {
        key.strip_prefix(self.prefix.as_str())?
            .strip_prefix(SEARCH_PREFIX)
    }

    fn decode_sort(&self, column: &str, pairs: &BTreeMap<String, String>) -> Option<TableSort> {
        if column.is_empty() {
            return None;
        }
        let direction = self.decode_direction(pairs, KEY_DIRECTION);
        Some(TableSort::new(column, direction))
    }

    fn decode_group(&self, column: &str, pairs: &BTreeMap<String, String>) -> Option<TableGroup> {
        if column.is_empty() {
            return None;
        }
        let direction = self.decode_direction(pairs, KEY_GROUP_DIRECTION);
        Some(TableGroup::new(column, direction))
    }

    fn decode_direction(&self, pairs: &BTreeMap<String, String>, key: &str) -> SortDirection {
        pairs
            .get(&self.key(key))
            .map(String::as_str)
            .and_then(SortDirection::parse)
            .unwrap_or(SortDirection::Ascending)
    }

    fn decode_page(&self, pairs: &BTreeMap<String, String>, defaults: &TableQuery) -> u32 {
        pairs
            .get(&self.key(KEY_PAGE))
            .and_then(|raw| raw.parse::<u32>().ok())
            .unwrap_or_else(|| defaults.page())
    }

    fn decode_filters(
        &self,
        pairs: &BTreeMap<String, String>,
        defaults: &TableQuery,
        result: &mut TableQuery,
    ) {
        let mut names: BTreeSet<&str> = defaults.filters().keys().map(String::as_str).collect();
        names.extend(pairs.keys().filter_map(|key| self.filter_name(key)));
        for name in names {
            if !self.capabilities.allows_filter(name) {
                continue;
            }
            let Some(raw) = pairs.get(&self.filter_key(name)) else {
                continue;
            };
            match decode_filter_value(raw, defaults.filter(name)) {
                Some(value) => result.set_filter(name, value),
                None => result.clear_filter(name),
            }
        }
    }

    fn decode_column_searches(
        &self,
        pairs: &BTreeMap<String, String>,
        defaults: &TableQuery,
        result: &mut TableQuery,
    ) {
        let mut names: BTreeSet<&str> = defaults
            .column_searches()
            .keys()
            .map(String::as_str)
            .collect();
        names.extend(pairs.keys().filter_map(|key| self.column_search_name(key)));
        for name in names {
            if !self.capabilities.allows_column_search(name) {
                continue;
            }
            if let Some(raw) = pairs.get(&self.column_search_key(name)) {
                result.set_column_search(name, raw.clone());
            }
        }
    }

    fn own_pairs(&self, query: &TableQuery, defaults: &TableQuery) -> Vec<String> {
        let mut pairs = Vec::new();
        if query.search() != defaults.search() {
            pairs.push(pair(&self.key(KEY_SEARCH), query.search()));
        }
        if query.sort() != defaults.sort() {
            pairs.extend(self.sort_pairs(query));
        }
        if query.group() != defaults.group() {
            pairs.extend(self.group_pairs(query));
        }
        if query.per_page() != defaults.per_page() {
            pairs.push(pair(&self.key(KEY_PER_PAGE), &query.per_page().to_string()));
        }
        pairs.extend(self.column_search_pairs(query, defaults));
        pairs.extend(self.filter_pairs(query, defaults));
        pairs.extend(self.column_pairs(query, defaults));
        if query.uses_cursor() {
            pairs.push(pair(
                &self.key(KEY_CURSOR),
                query.cursor().unwrap_or_default(),
            ));
        } else if defaults.uses_cursor() || query.page() != defaults.page() {
            pairs.push(pair(&self.key(KEY_PAGE), &query.page().to_string()));
        }
        pairs
    }

    fn sort_pairs(&self, query: &TableQuery) -> Vec<String> {
        match query.sort() {
            Some(sort) => vec![
                pair(&self.key(KEY_SORT), sort.column()),
                pair(&self.key(KEY_DIRECTION), sort.direction().as_str()),
            ],
            None => vec![pair(&self.key(KEY_SORT), "")],
        }
    }

    fn group_pairs(&self, query: &TableQuery) -> Vec<String> {
        match query.group() {
            Some(group) => vec![
                pair(&self.key(KEY_GROUP), group.column()),
                pair(&self.key(KEY_GROUP_DIRECTION), group.direction().as_str()),
            ],
            None => vec![pair(&self.key(KEY_GROUP), "")],
        }
    }

    fn column_pairs(&self, query: &TableQuery, defaults: &TableQuery) -> Vec<String> {
        match query.visible_columns() {
            Some(columns) if query.visible_columns() != defaults.visible_columns() => {
                let joined = columns.iter().cloned().collect::<Vec<_>>().join(",");
                vec![pair(&self.key(KEY_COLUMNS), &joined)]
            }
            _ => Vec::new(),
        }
    }

    fn filter_pairs(&self, query: &TableQuery, defaults: &TableQuery) -> Vec<String> {
        let mut pairs = Vec::new();
        for (name, value) in query.filters() {
            if defaults.filter(name) != Some(value) {
                pairs.push(pair(&self.filter_key(name), &encode_filter_value(value)));
            }
        }
        for name in defaults.filters().keys() {
            if query.filter(name).is_none() {
                pairs.push(pair(&self.filter_key(name), ""));
            }
        }
        pairs
    }

    fn column_search_pairs(&self, query: &TableQuery, defaults: &TableQuery) -> Vec<String> {
        let mut pairs = Vec::new();
        for (column, text) in query.column_searches() {
            if defaults.column_search(column) != Some(text.as_str()) {
                pairs.push(pair(&self.column_search_key(column), text));
            }
        }
        for column in defaults.column_searches().keys() {
            if query.column_search(column).is_none() {
                pairs.push(pair(&self.column_search_key(column), ""));
            }
        }
        pairs
    }
}

fn split_list(raw: &str) -> BTreeSet<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}
