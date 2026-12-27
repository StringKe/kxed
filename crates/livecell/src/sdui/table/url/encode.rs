//! `TableUrl` 的筛选与查询段编解码（含非 URL 条件转 `<表>_fref` 句柄）。

use super::codec::{decode_filter_value, encode_filter_value, pair, raw_pairs, segment_key};
use super::{
    KEY_FILTER_REF, KEY_GROUP, KEY_GROUP_DIRECTION, KEY_PAGE, KEY_PER_PAGE, KEY_SEARCH, KEY_TAB,
    MAX_URL_FILTER_VALUE_BYTES, TableUrl, snapshot,
};
use crate::sdui::table::query::TableQuery;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

impl TableUrl {
    pub(super) fn decode_filters(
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
            let shape = self.capabilities.filter_shape(name, defaults);
            match decode_filter_value(raw, shape.as_deref()) {
                Some(value) => result.set_filter(name, value),
                None => result.clear_filter(name),
            }
        }
    }

    pub(super) fn decode_column_searches(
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

    pub(super) fn preserved_external_pairs<'a>(&'a self, existing: &'a str) -> Vec<String> {
        raw_pairs(existing)
            .filter(|segment| !self.owns(&segment_key(segment)))
            .map(|segment| segment.to_string())
            .collect()
    }

    pub(super) fn non_sort_after_pairs(
        &self,
        query: &TableQuery,
        defaults: &TableQuery,
    ) -> Vec<String> {
        let mut pairs = Vec::new();
        if query.group() != defaults.group() {
            pairs.extend(self.group_pairs(query));
        }
        if query.per_page() != defaults.per_page() {
            pairs.push(pair(&self.key(KEY_PER_PAGE), &query.per_page().to_string()));
        }
        pairs.extend(self.column_search_pairs(query, defaults));
        pairs.extend(self.filter_pairs(query, defaults));
        if query.tab() != defaults.tab() {
            pairs.push(pair(&self.key(KEY_TAB), query.tab().unwrap_or_default()));
        }
        pairs.extend(self.view_pairs(query, defaults));
        pairs
    }

    pub(super) fn own_pairs(&self, query: &TableQuery, defaults: &TableQuery) -> Vec<String> {
        let mut pairs = Vec::new();
        if query.search() != defaults.search() {
            pairs.push(pair(&self.key(KEY_SEARCH), query.search()));
        }
        if query.sorts() != defaults.sorts() {
            pairs.extend(self.sort_pairs(query));
        }
        pairs.extend(self.non_sort_after_pairs(query, defaults));
        if query.uses_cursor() {
            pairs.extend(self.cursor_pairs(query, defaults));
        } else if defaults.uses_cursor() || query.page() != defaults.page() {
            pairs.push(pair(&self.key(KEY_PAGE), &query.page().to_string()));
        }
        pairs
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

    fn filter_pairs(&self, query: &TableQuery, defaults: &TableQuery) -> Vec<String> {
        let mut pairs = Vec::new();
        let mut off_url = BTreeMap::<String, Value>::new();
        for (name, value) in query.filters() {
            if defaults.filter(name) == Some(value) {
                continue;
            }
            let encoded = encode_filter_value(value);
            if self.capabilities.is_off_url_filter(name)
                || encoded.len() > MAX_URL_FILTER_VALUE_BYTES
            {
                off_url.insert(name.clone(), value.clone());
            } else {
                pairs.push(pair(&self.filter_key(name), &encoded));
            }
        }
        for name in defaults.filters().keys() {
            if query.filter(name).is_none() {
                pairs.push(pair(&self.filter_key(name), ""));
            }
        }
        if !off_url.is_empty() {
            let token = snapshot::put_snapshot(&self.viewer_scope, &self.table, off_url);
            pairs.push(pair(&self.key(KEY_FILTER_REF), &token));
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
