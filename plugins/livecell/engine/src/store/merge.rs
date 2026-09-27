//! field store 与组件 schema state 的合并视图，以及集合写入前把视图里的数组物化进 store。
//! 对象逐层合并、数组与标量整值覆盖：store 只记客户端写过的路径，顶层覆盖会让
//! `profile.name` 的一次编辑抹掉 `profile` 下的其余字段。

use super::budget::{index, FieldLimit, Meter};
use super::{get_path, path_within_limits, write_path, FIELD_ADD, FIELD_REMOVE, FIELD_REORDER};
use crate::{ComponentEvent, ComponentOperation};
use serde_json::Value;

/// store 缺某条数组路径时给出它在合并视图里的取值，入参是当前 store 与路径。
pub type CollectionSource<'a> = &'a dyn Fn(&Value, &str) -> Option<Vec<Value>>;

pub fn merge_schema(component_state: Value, field_store: &Value) -> Value {
    match field_store {
        Value::Null => component_state,
        store => overlay(component_state, store),
    }
}

fn overlay(base: Value, store: &Value) -> Value {
    let (Value::Object(mut left), Value::Object(right)) = (base, store) else {
        return store.clone();
    };
    for (key, value) in right {
        match left.get_mut(key) {
            Some(slot) => {
                let merged = overlay(slot.take(), value);
                *slot = merged;
            }
            None => {
                left.insert(key.clone(), value.clone());
            }
        }
    }
    Value::Object(left)
}

/// 不构造合并结果，直接按 `merge_schema` 的覆盖规则取某条路径上的数组。
pub fn merged_array<'a>(base: &'a Value, store: &'a Value, path: &str) -> Option<&'a Vec<Value>> {
    let mut base = Some(base);
    let mut store = Some(store);
    for segment in path.split('.') {
        if let Some(top) = store {
            if !(top.is_object() && base.is_some_and(Value::is_object)) {
                base = None;
            }
        }
        base = base.and_then(|value| child(value, segment));
        store = store.and_then(|value| child(value, segment));
    }
    match store {
        Some(value) => value.as_array(),
        None => base.and_then(Value::as_array),
    }
}

fn child<'a>(value: &'a Value, segment: &str) -> Option<&'a Value> {
    match value {
        Value::Object(object) => object.get(segment),
        Value::Array(items) => items.get(index(segment)?),
        _ => None,
    }
}

/// 路径途中的每个数组下标都指向 store 里已有的元素。不成立时写入会在已有数组里补齐空元素，
/// 过期按钮因此能让已删除的条目以空对象复活。
pub(super) fn indices_exist(store: &Value, segments: &[&str]) -> bool {
    let mut current = Some(store);
    for segment in segments {
        current = match (index(segment), current) {
            (Some(offset), Some(Value::Array(items))) => match items.get(offset) {
                Some(item) => Some(item),
                None => return false,
            },
            (Some(_), _) => return false,
            (None, Some(Value::Object(object))) => object.get(*segment),
            (None, _) => None,
        };
    }
    true
}

/// 下标写入与集合操作只改 store 里的数组，store 还没有这份数组时先把合并视图里的整份拷进来，
/// 否则一次写入会用只含一条的新数组整块盖掉组件 state 或声明值里的其余条目。
pub(super) fn materialize(
    store: &mut Value,
    event: &ComponentEvent,
    source: CollectionSource<'_>,
    meter: &mut Meter<'_>,
) -> Result<(), FieldLimit> {
    let (path, collection) = match &event.operation {
        ComponentOperation::Update { .. } => match event.target.strip_prefix("field:") {
            Some(path) => (path, false),
            None => return Ok(()),
        },
        ComponentOperation::Call { params, .. } => match event.target.as_str() {
            FIELD_ADD | FIELD_REMOVE | FIELD_REORDER => {
                match params.first().and_then(Value::as_str) {
                    Some(name) if !name.is_empty() => (name, true),
                    _ => return Ok(()),
                }
            }
            _ => return Ok(()),
        },
    };
    let segments: Vec<&str> = path.split('.').collect();
    if !path_within_limits(&segments) {
        return Ok(());
    }
    for end in 1..=segments.len() {
        let wanted = match segments.get(end) {
            Some(next) => index(next).is_some(),
            None => collection,
        };
        if !wanted {
            continue;
        }
        let prefix = segments[..end].join(".");
        if get_path(store, &prefix).is_some() {
            continue;
        }
        if !indices_exist(store, &segments[..end]) {
            return Ok(());
        }
        if let Some(items) = source(store, &prefix) {
            write_path(store, &prefix, Value::Array(items), meter)?;
        }
    }
    Ok(())
}
