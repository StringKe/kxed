//! `$field.duplicate [name, index, identity?]`：复制的是应用那一刻合并视图里的条目，而不是渲染时的快照，同一次渲染上先改条目再点复制，副本带着改过的值。
//! 只复制渲染登记里该条目页面可见的字段，字段清单由服务端渲染给出，客户端给不出：未渲染的组件 state 不会经复制进入 store 与快照。

use super::budget::{self, FieldLimit, Meter};
use super::collection::{array_at, by_id, index_param, locate, next_item_key, pin};
use super::merge::{merged_array, CollectionBase};
use super::{get_path, item_keys, path_fits_limits, FieldApply};
use crate::MAX_FIELD_INDEX;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub(super) fn apply(
    store: &mut Value,
    name: &str,
    params: &[Value],
    base: &CollectionBase<'_>,
    meter: &mut Meter<'_>,
) -> Result<FieldApply, FieldLimit> {
    let segments: Vec<&str> = name.split('.').collect();
    if segments.len() > 1 && !path_fits_limits(&segments) {
        return Err(FieldLimit::Path);
    }
    if params.get(2).is_some_and(by_id) {
        pin(store, name, base, meter)?;
    }
    let Some(items) = get_path(store, name).and_then(Value::as_array) else {
        return Ok(FieldApply::Dropped);
    };
    let hint = index_param(params.get(1)).unwrap_or_default();
    let at = match params.get(2) {
        Some(expect) => locate(store, name, hint, expect, base),
        None => Some(hint),
    };
    let merged = merged_array(base.state(), store, name).unwrap_or_default();
    let Some((at, source)) = at.and_then(|at| Some((at, merged.get(at)?))) else {
        return Ok(FieldApply::Dropped);
    };
    let Some(key) = item_keys(&merged).into_iter().nth(at) else {
        return Ok(FieldApply::Dropped);
    };
    let Some(fields) = base.copied_fields(name, &key) else {
        return Ok(FieldApply::Dropped);
    };
    let Some(id) = next_item_key(super::identity::max_id(&merged)) else {
        return Ok(FieldApply::Dropped);
    };
    let mut copy = match project(source, fields) {
        Some(Value::Object(copy)) => copy,
        _ => Map::new(),
    };
    copy.insert("id".to_string(), json!(id));
    let copy = vec![Value::Object(copy)];
    if items.len() + 1 > MAX_FIELD_INDEX + 1 {
        return Err(FieldLimit::Items);
    }
    meter.charge(|| budget::append_delta(items, &copy))?;
    array_at(store, name).extend(copy);
    Ok(FieldApply::Consumed)
}

#[derive(Default)]
struct PathTree(BTreeMap<String, PathTree>);

/// 条目只保留渲染过的路径：叶子保留整值，中间节点只保留渲染过的子路径，数组按下标对应。
fn project(item: &Value, fields: &[String]) -> Option<Value> {
    let mut tree = PathTree::default();
    for field in fields {
        if field.is_empty() {
            return Some(item.clone());
        }
        let mut node = &mut tree;
        for segment in field.split('.') {
            node = node.0.entry(segment.to_string()).or_default();
        }
    }
    if tree.0.is_empty() {
        return None;
    }
    tree.prune(item)
}

impl PathTree {
    fn prune(&self, value: &Value) -> Option<Value> {
        if self.0.is_empty() {
            return Some(value.clone());
        }
        match value {
            Value::Object(entries) => Some(Value::Object(
                self.0
                    .iter()
                    .filter_map(|(key, child)| Some((key.clone(), child.prune(entries.get(key)?)?)))
                    .collect(),
            )),
            Value::Array(items) => Some(Value::Array(
                items
                    .iter()
                    .enumerate()
                    .filter_map(|(index, item)| self.0.get(&index.to_string())?.prune(item))
                    .collect(),
            )),
            _ => None,
        }
    }
}
