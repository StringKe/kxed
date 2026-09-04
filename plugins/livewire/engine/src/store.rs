//! 字段值存储：wire 侧 `$field.*` 操作名、store 写入判定与敏感路径登记。
//! runtime 只认识路径与 JSON 值，字段与布局类型属于上层 schema crate。

pub mod sensitive;
#[cfg(test)]
mod tests;

use crate::{
    ComponentEvent, ComponentOperation, MAX_FIELD_INDEX, MAX_FIELD_PATH_GROWTH,
    MAX_FIELD_PATH_SEGMENTS,
};
use serde_json::{json, Map, Value};

pub const FIELD_ADD: &str = "$field.add";
pub const FIELD_REMOVE: &str = "$field.remove";
pub const FIELD_REORDER: &str = "$field.reorder";
pub const FIELD_SELECT: &str = "$field.select";
pub const FIELD_NEXT: &str = "$field.next";
pub const FIELD_PREV: &str = "$field.prev";
pub const FIELD_LOAD_MORE: &str = "$field.loadMore";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldApply {
    Ignored,
    Written,
    Consumed,
    /// 路径超出结构上限，store 未被改写：必须在任何扩容之前判定，否则
    /// `field:a.100000000.b` 这样的短路径会在校验前就把进程撑爆。
    Rejected,
}

pub fn merge_schema(component_state: Value, field_store: &Value) -> Value {
    match (component_state, field_store) {
        (Value::Object(mut left), Value::Object(right)) => {
            for (key, value) in right {
                left.insert(key.clone(), value.clone());
            }
            Value::Object(left)
        }
        (left, Value::Null) => left,
        (_, store) => store.clone(),
    }
}

pub fn apply_field_operation(store: &mut Value, event: &ComponentEvent) -> FieldApply {
    match &event.operation {
        ComponentOperation::Update { value } => {
            let Some(path) = field_path(&event.target) else {
                return FieldApply::Ignored;
            };
            if set_path(store, path, value.clone()) {
                FieldApply::Written
            } else {
                FieldApply::Rejected
            }
        }
        ComponentOperation::Call { params, .. } => apply_call(store, &event.target, params),
    }
}

fn apply_call(store: &mut Value, target: &str, params: &[Value]) -> FieldApply {
    let name = params.first().and_then(Value::as_str).unwrap_or("");
    if name.is_empty() {
        return FieldApply::Ignored;
    }
    match target {
        FIELD_ADD => {
            push_item(store, name, params.get(1).cloned());
            FieldApply::Consumed
        }
        FIELD_REMOVE => {
            remove_item(store, name, index_param(params.get(1)));
            FieldApply::Consumed
        }
        FIELD_REORDER => {
            reorder_item(
                store,
                name,
                index_param(params.get(1)),
                params.get(2).and_then(Value::as_i64).unwrap_or(0),
            );
            FieldApply::Consumed
        }
        FIELD_SELECT => consumed(set_path(
            store,
            name,
            params.get(1).cloned().unwrap_or(Value::Null),
        )),
        FIELD_NEXT => consumed(step(store, name, 1)),
        FIELD_PREV => consumed(step(store, name, -1)),
        FIELD_LOAD_MORE => {
            let page_key = format!("{name}:page");
            let page = get_path(store, &page_key)
                .and_then(Value::as_u64)
                .unwrap_or(0);
            consumed(set_path(store, &page_key, json!(page.saturating_add(1))))
        }
        _ => FieldApply::Ignored,
    }
}

fn consumed(written: bool) -> FieldApply {
    if written {
        FieldApply::Consumed
    } else {
        FieldApply::Rejected
    }
}

fn field_path(target: &str) -> Option<&str> {
    target.strip_prefix("field:")
}

fn index_param(value: Option<&Value>) -> usize {
    match value {
        Some(Value::Number(number)) => number.as_u64().unwrap_or(0) as usize,
        Some(Value::String(text)) => text.parse().unwrap_or(0),
        _ => 0,
    }
}

fn object_mut(store: &mut Value) -> &mut Map<String, Value> {
    if !store.is_object() {
        *store = json!({});
    }
    store.as_object_mut().expect("field store object")
}

fn array_mut<'a>(store: &'a mut Value, name: &str) -> &'a mut Vec<Value> {
    let object = object_mut(store);
    if !object.get(name).is_some_and(Value::is_array) {
        object.insert(name.to_string(), json!([]));
    }
    object
        .get_mut(name)
        .and_then(Value::as_array_mut)
        .expect("field store array")
}

fn push_item(store: &mut Value, name: &str, item: Option<Value>) {
    let items = array_mut(store, name);
    let key = next_item_key(items);
    items.push(match item {
        Some(Value::String(kind)) => json!({"id": key, "kind": kind}),
        Some(Value::Object(mut object)) => {
            object.entry("id").or_insert_with(|| json!(key));
            Value::Object(object)
        }
        Some(value) => value,
        None => json!({"id": key}),
    });
}

fn next_item_key(items: &[Value]) -> String {
    let mut max = 0_u64;
    for item in items {
        let Some(key) = item.get("id") else {
            continue;
        };
        let n = match key {
            Value::Number(number) => number.as_u64().unwrap_or(0),
            Value::String(text) => text.parse().unwrap_or(0),
            _ => 0,
        };
        if n > max {
            max = n;
        }
    }
    (max + 1).to_string()
}

fn remove_item(store: &mut Value, name: &str, index: usize) {
    let items = array_mut(store, name);
    if index < items.len() {
        items.remove(index);
    }
}

fn reorder_item(store: &mut Value, name: &str, index: usize, direction: i64) {
    let items = array_mut(store, name);
    let next = index as i64 + direction;
    if next < 0 || next >= items.len() as i64 || index >= items.len() {
        return;
    }
    items.swap(index, next as usize);
}

fn step(store: &mut Value, name: &str, delta: i64) -> bool {
    let current = get_path(store, name).and_then(Value::as_i64).unwrap_or(0);
    set_path(store, name, json!(current.saturating_add(delta).max(0)))
}

pub fn get_path<'a>(store: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = store;
    for segment in path.split('.') {
        current = match current {
            Value::Object(object) => object.get(segment)?,
            Value::Array(items) => items.get(segment.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(current)
}

/// 写入前先按结构上限判定，判定通过才动 store：返回 false 表示整条路径被拒绝且 store 未被改写。
fn set_path(store: &mut Value, path: &str, value: Value) -> bool {
    if !path.contains('.') {
        object_mut(store).insert(path.to_string(), value);
        return true;
    }
    let segments: Vec<&str> = path.split('.').collect();
    if !path_within_limits(&segments) {
        return false;
    }
    let mut current = store;
    for (index, segment) in segments.iter().enumerate() {
        let last = index + 1 == segments.len();
        if last {
            match current {
                Value::Object(object) => {
                    object.insert((*segment).to_string(), value);
                }
                Value::Array(items) => {
                    if let Ok(offset) = segment.parse::<usize>() {
                        if offset < items.len() {
                            items[offset] = value;
                        }
                    }
                }
                _ => {}
            }
            return true;
        }
        let next_is_index = segments[index + 1].parse::<usize>().is_ok();
        current = descend(current, segment, next_is_index);
    }
    true
}

/// 判定只看路径本身，一次分配都不做：段数、单个下标与全路径可新建元素总数同时成立才放行。
/// 元素总数按下标上界估算而不查现有长度，宁可多拒也不在遍历途中半路失败留下改了一半的 store。
fn path_within_limits(segments: &[&str]) -> bool {
    if segments.len() > MAX_FIELD_PATH_SEGMENTS {
        return false;
    }
    let mut growth = 0_usize;
    for segment in segments {
        let Ok(offset) = segment.parse::<usize>() else {
            continue;
        };
        if offset > MAX_FIELD_INDEX {
            return false;
        }
        growth = growth.saturating_add(offset + 1);
        if growth > MAX_FIELD_PATH_GROWTH {
            return false;
        }
    }
    true
}

fn descend<'a>(current: &'a mut Value, segment: &str, next_is_index: bool) -> &'a mut Value {
    if let Ok(offset) = segment.parse::<usize>() {
        if !current.is_array() {
            *current = json!([]);
        }
        let items = current.as_array_mut().expect("path array");
        while items.len() <= offset {
            items.push(if next_is_index { json!([]) } else { json!({}) });
        }
        return &mut items[offset];
    }
    if !current.is_object() {
        *current = json!({});
    }
    let object = current.as_object_mut().expect("path object");
    object.entry(segment.to_string()).or_insert_with(|| {
        if next_is_index {
            json!([])
        } else {
            json!({})
        }
    })
}
