//! 视图偏好的 URL 往返：可见列、列顺序与密度。它们不改变结果集，但同样是可分享、可回退的状态，换进程重挂之后表格仍按同一套列设置渲染。

use super::codec::pair;
use super::{TableUrl, KEY_COLUMNS, KEY_DENSITY, KEY_ORDER, KEY_PIN};
use crate::sdui::table::column::ColumnFixed;
use crate::sdui::table::query::{TableDensity, TableQuery};
use std::collections::{BTreeMap, BTreeSet};

impl TableUrl {
    /// 列顺序与列固定只保留声明过的列名；密度解不出时沿用 defaults。
    pub(super) fn decode_view(&self, pairs: &BTreeMap<String, String>, result: &mut TableQuery) {
        if let Some(raw) = pairs.get(&self.key(KEY_COLUMNS)) {
            result.set_visible_columns(Some(split_list(raw).collect()));
        }
        if let Some(raw) = pairs.get(&self.key(KEY_ORDER)) {
            let declared = self.capabilities.declared_columns();
            let order: Vec<String> = split_list(raw)
                .filter(|name| declared.is_empty() || declared.contains(name))
                .collect();
            result.set_column_order((!order.is_empty()).then_some(order));
        }
        if let Some(raw) = pairs.get(&self.key(KEY_PIN)) {
            let declared = self.capabilities.declared_columns();
            let pins = parse_pins(raw, declared);
            result.set_pinned_columns(pins);
        }
        if let Some(density) = pairs
            .get(&self.key(KEY_DENSITY))
            .map(String::as_str)
            .and_then(TableDensity::parse)
        {
            result.set_density(Some(density));
        }
    }

    pub(super) fn view_pairs(&self, query: &TableQuery, defaults: &TableQuery) -> Vec<String> {
        let mut pairs = Vec::new();
        if let Some(columns) = query.visible_columns() {
            if query.visible_columns() != defaults.visible_columns() {
                let joined = columns.iter().cloned().collect::<Vec<_>>().join(",");
                pairs.push(pair(&self.key(KEY_COLUMNS), &joined));
            }
        }
        if let Some(order) = query.column_order() {
            if query.column_order() != defaults.column_order() {
                pairs.push(pair(&self.key(KEY_ORDER), &order.join(",")));
            }
        }
        if query.pinned_columns() != defaults.pinned_columns() {
            let encoded = encode_pins(query.pinned_columns());
            pairs.push(pair(&self.key(KEY_PIN), &encoded));
        }
        if let Some(density) = query.density() {
            if query.density() != defaults.density() {
                pairs.push(pair(&self.key(KEY_DENSITY), density.as_str()));
            }
        }
        pairs
    }
}

fn parse_pins(raw: &str, declared: &[String]) -> BTreeMap<String, Option<ColumnFixed>> {
    let mut pins = BTreeMap::new();
    for entry in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let Some((column, side)) = entry.rsplit_once(':') else {
            continue;
        };
        let column = column.trim();
        if column.is_empty() || (!declared.is_empty() && !declared.iter().any(|c| c == column)) {
            continue;
        }
        match side.trim().to_ascii_lowercase().as_str() {
            "none" | "unpin" => {
                pins.insert(column.to_string(), None);
            }
            other => {
                if let Some(fixed) = ColumnFixed::parse(other) {
                    pins.insert(column.to_string(), Some(fixed));
                }
            }
        }
    }
    pins
}

fn encode_pins(pins: &BTreeMap<String, Option<ColumnFixed>>) -> String {
    pins.iter()
        .map(|(column, side)| {
            let tag = side.map_or("none", ColumnFixed::as_str);
            format!("{column}:{tag}")
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn split_list(raw: &str) -> impl Iterator<Item = String> + '_ {
    let mut seen = BTreeSet::new();
    raw.split(',')
        .map(str::trim)
        .filter(move |item| !item.is_empty() && seen.insert(item.to_string()))
        .map(str::to_string)
}
