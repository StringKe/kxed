//! 查询状态与 URL query string 的双向转换。可分享、可回退、可粘贴的状态进 URL，表格因此在浏览器前进后退与换进程重挂之后仍然停在同一页。

mod codec;
mod encode;
pub(crate) mod snapshot;
mod sort;
mod view;

pub(crate) use codec::{decode_filter_value, element_shape};
pub use snapshot::{viewer_scope, KEY_FILTER_REF, MAX_URL_FILTER_VALUE_BYTES};
pub(crate) use sort::SortUrlTemplate;

use super::query::{SortDirection, TableCapabilities, TableGroup, TableQuery};
use codec::{pair, parse_pairs};
use std::collections::BTreeMap;

/// 历史通用条件构造器的废弃 URL 参数名：解码时直接忽略回落默认，导航编码时顺手清掉以免滞留在地址栏。
const LEGACY_KEY_FILTER_RULES: &str = "fc";
const LEGACY_KEY_FILTER_MATCH: &str = "fm";

pub const KEY_SEARCH: &str = "search";
pub const KEY_SORT: &str = "sort";
pub const KEY_DIRECTION: &str = "dir";
pub const KEY_GROUP: &str = "group";
pub const KEY_GROUP_DIRECTION: &str = "group_dir";
pub const KEY_COLUMNS: &str = "cols";
pub const KEY_ORDER: &str = "order";
pub const KEY_PIN: &str = "pin";
pub const KEY_DENSITY: &str = "density";
pub const KEY_PAGE: &str = "page";
pub const KEY_CURSOR: &str = "cursor";
pub const KEY_PER_PAGE: &str = "per_page";
pub const KEY_TAB: &str = "tab";

/// 筛选键的命名空间。有了它，名叫 `page` 的筛选也不会顶掉页码键。
pub const FILTER_PREFIX: &str = "f_";

/// 单列搜索键的命名空间，与筛选各占一段前缀。
pub const SEARCH_PREFIX: &str = "s_";

/// 一张表在 URL 里占用的键。多张表同页时用表名做前缀隔开，表名必须是 URL 与 field path 都安全的普通标识符。
#[derive(Clone, Debug)]
pub struct TableUrl {
    table: String,
    prefix: String,
    capabilities: TableCapabilities,
    viewer_scope: String,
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
            viewer_scope: String::new(),
        }
    }

    pub fn with_capabilities(mut self, capabilities: TableCapabilities) -> Self {
        self.capabilities = capabilities;
        self
    }

    /// 绑定筛选快照句柄的隔离作用域（租户 + 主体），防止跨用户或跨租户复用 `<表>_fref`。
    pub fn with_viewer_scope(mut self, scope: impl Into<String>) -> Self {
        self.viewer_scope = scope.into();
        self
    }

    pub(crate) fn set_viewer_scope(&mut self, scope: String) {
        self.viewer_scope = scope;
    }

    /// 切换表名及其 URL 键前缀，保留已声明的能力集与身份作用域；供同一主题内多张嵌入式子表按稳定 slug 隔离参数。
    #[cfg(feature = "fly")]
    pub(crate) fn set_table(&mut self, table: impl Into<String>) {
        let table = table.into();
        self.prefix = if table.is_empty() {
            String::new()
        } else {
            format!("{table}_")
        };
        self.table = table;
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

    /// 从 query string 重建查询：缺席的键与未声明的搜索、排序、分组、筛选键都沿用 defaults，筛选值按 defaults 的 JSON 形状回解，空串表示清除。
    /// 分页模式只由 defaults 决定：游标表是为避开总数统计与深 offset，URL 页码不能把它切回页码模式，反之亦然。
    pub fn decode(&self, query: &str, defaults: &TableQuery) -> TableQuery {
        self.decode_checked(query, defaults).0
    }

    /// 与 [`Self::decode`] 相同，额外报告 URL 中显式携带的 `<表>_fref` 是否因过期或跨用户未能还原，供导出等敏感路径执行 fail-closed 拒绝。
    pub fn decode_checked(&self, query: &str, defaults: &TableQuery) -> (TableQuery, bool) {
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
        if let Some(raw) = pairs.get(&self.key(KEY_SORT)) {
            if let Some(sorts) = self.decode_sorts(raw, &pairs, defaults) {
                result.set_sorts(sorts);
            }
        }
        if let Some(column) = pairs.get(&self.key(KEY_GROUP)) {
            if column.is_empty() || allowed.allows_group_in(column, defaults) {
                result.set_group(self.decode_group(column, &pairs));
            }
        }
        self.decode_view(&pairs, &mut result);
        self.decode_column_searches(&pairs, defaults, &mut result);
        self.decode_filters(&pairs, defaults, &mut result);
        let missing_ref = self.decode_filter_ref(&pairs, &mut result);
        if let Some(tab) = pairs.get(&self.key(KEY_TAB)).or_else(|| pairs.get(KEY_TAB)) {
            if tab.is_empty() || allowed.allows_tab_in(tab, defaults) {
                result.set_tab((!tab.is_empty()).then(|| tab.clone()));
            }
        }
        if defaults.uses_cursor() {
            let cursor = pairs
                .get(&self.key(KEY_CURSOR))
                .cloned()
                .or_else(|| defaults.cursor().map(str::to_string));
            result.set_cursor(cursor);
            result.set_cursor_page(self.decode_page(&pairs, defaults));
        } else {
            result.set_page(self.decode_page(&pairs, defaults));
        }
        (result, missing_ref)
    }

    fn decode_filter_ref(&self, pairs: &BTreeMap<String, String>, result: &mut TableQuery) -> bool {
        let Some(token) = pairs
            .get(&self.key(KEY_FILTER_REF))
            .map(String::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
        else {
            return false;
        };
        let Some(saved) = snapshot::get_snapshot(&self.viewer_scope, &self.table, token) else {
            return true;
        };
        for (name, value) in saved {
            if self.capabilities.allows_filter(&name) {
                result.set_filter(name, value);
            }
        }
        false
    }

    /// 把本表的查询写回 query string：其他表与未知键按原顺序原样保留，等于 defaults 的键不出现，被清掉的默认筛选写成空串。
    pub fn encode(&self, existing: &str, query: &TableQuery, defaults: &TableQuery) -> String {
        let mut parts = self.preserved_external_pairs(existing);
        parts.extend(self.own_pairs(query, defaults));
        parts.join("&")
    }

    fn owns(&self, key: &str) -> bool {
        if key == KEY_TAB && self.capabilities.has_tabs() {
            return true;
        }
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
                | KEY_ORDER
                | KEY_PIN
                | KEY_DENSITY
                | KEY_PAGE
                | KEY_CURSOR
                | KEY_PER_PAGE
                | KEY_TAB
                | KEY_FILTER_REF
                | LEGACY_KEY_FILTER_RULES
                | LEGACY_KEY_FILTER_MATCH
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

    fn decode_group(&self, column: &str, pairs: &BTreeMap<String, String>) -> Option<TableGroup> {
        if column.is_empty() {
            return None;
        }
        let direction = self.decode_direction(pairs, KEY_GROUP_DIRECTION);
        Some(TableGroup::new(column, direction))
    }

    pub(super) fn decode_direction(
        &self,
        pairs: &BTreeMap<String, String>,
        key: &str,
    ) -> SortDirection {
        pairs
            .get(&self.key(key))
            .map(String::as_str)
            .and_then(SortDirection::parse)
            .unwrap_or(SortDirection::Ascending)
    }

    /// 游标模式的地址：游标与默认不同时写出，非首页再带上页序号（只用于显示，不参与取数）。
    pub(super) fn cursor_pairs(&self, query: &TableQuery, defaults: &TableQuery) -> Vec<String> {
        let cursor = (query.cursor() != defaults.cursor())
            .then(|| pair(&self.key(KEY_CURSOR), query.cursor().unwrap_or_default()));
        let page = (query.cursor_page() > 1)
            .then(|| pair(&self.key(KEY_PAGE), &query.cursor_page().to_string()));
        cursor.into_iter().chain(page).collect()
    }

    fn decode_page(&self, pairs: &BTreeMap<String, String>, defaults: &TableQuery) -> u32 {
        pairs
            .get(&self.key(KEY_PAGE))
            .and_then(|raw| raw.parse::<u32>().ok())
            .unwrap_or_else(|| defaults.page())
    }
}
