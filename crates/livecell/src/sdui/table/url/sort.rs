//! 单列与多列排序的 URL 编解码：单列保持 `sort=<col>&dir=<asc|desc>` 兼容写法，多列写成 `sort=col1:asc,col2:desc`。

use super::codec::pair;
use super::{TableUrl, KEY_DIRECTION, KEY_SORT};
use crate::sdui::table::query::{SortDirection, TableQuery, TableSort};
use std::collections::BTreeMap;

impl TableUrl {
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
