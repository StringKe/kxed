//! 字段值存储：wire 侧 `$field.*` 操作名、store 写入判定与敏感路径登记。
//! runtime 只认识路径与 JSON 值，字段与布局类型属于上层 schema crate。

mod budget;
pub mod sensitive;
#[cfg(test)]
mod tests;

use crate::{
    ComponentEvent, ComponentOperation, MAX_FIELD_INDEX, MAX_FIELD_PATH_GROWTH,
    MAX_FIELD_PATH_SEGMENTS,
};
use budget::{index, Meter};
pub(crate) use budget::{json_len, FieldLimit, EMPTY_STORE_BYTES};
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
    /// 路径超出结构上限或数组已满，store 未被改写：必须在任何扩容之前判定，否则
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
    apply(store, event, &mut Meter::unbounded()).unwrap_or(FieldApply::Rejected)
}

/// page store 的计账写入：`used` 是当前 store 的序列化字节数，写入后仍不超过 `limit`
/// 才落地；数组元素数另受 `MAX_FIELD_INDEX` 约束。被拒时 store 与 `used` 都不变。
pub(crate) fn apply_field_operation_within(
    store: &mut Value,
    used: &mut usize,
    limit: usize,
    event: &ComponentEvent,
) -> Result<FieldApply, FieldLimit> {
    apply(store, event, &mut Meter::bounded(used, limit))
}

fn apply(
    store: &mut Value,
    event: &ComponentEvent,
    meter: &mut Meter<'_>,
) -> Result<FieldApply, FieldLimit> {
    match &event.operation {
        ComponentOperation::Update { value } => {
            let Some(path) = field_path(&event.target) else {
                return Ok(FieldApply::Ignored);
            };
            write_path(store, path, value.clone(), meter)?;
            Ok(FieldApply::Written)
        }
        ComponentOperation::Call { params, .. } => apply_call(store, &event.target, params, meter),
    }
}

fn apply_call(
    store: &mut Value,
    target: &str,
    params: &[Value],
    meter: &mut Meter<'_>,
) -> Result<FieldApply, FieldLimit> {
    let name = params.first().and_then(Value::as_str).unwrap_or("");
    if name.is_empty() {
        return Ok(FieldApply::Ignored);
    }
    match target {
        FIELD_ADD | FIELD_REMOVE | FIELD_REORDER => {
            return apply_collection(store, target, name, params, meter)
        }
        FIELD_SELECT => write_path(
            store,
            name,
            params.get(1).cloned().unwrap_or(Value::Null),
            meter,
        )?,
        FIELD_NEXT => step(store, name, 1, meter)?,
        FIELD_PREV => step(store, name, -1, meter)?,
        FIELD_LOAD_MORE => {
            let page_key = format!("{name}:page");
            let page = get_path(store, &page_key)
                .and_then(Value::as_u64)
                .unwrap_or(0);
            write_path(store, &page_key, json!(page.saturating_add(1)), meter)?;
        }
        _ => return Ok(FieldApply::Ignored),
    }
    Ok(FieldApply::Consumed)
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

/// 集合字段名与 `field:` 路径同构：嵌套 Repeater、TagsInput 的名字带作用域前缀，按 `.` 分段定位。
fn apply_collection(
    store: &mut Value,
    target: &str,
    name: &str,
    params: &[Value],
    meter: &mut Meter<'_>,
) -> Result<FieldApply, FieldLimit> {
    let Some(items) = get_path(store, name).and_then(Value::as_array) else {
        // 目标还不是数组时整条走一次路径写入，落点、错型替换、路径上限与字节增量都与 `write_path` 同源。
        let fresh = match target {
            FIELD_ADD => vec![new_item(&[], params.get(1).cloned())],
            _ => Vec::new(),
        };
        write_path(store, name, Value::Array(fresh), meter)?;
        return Ok(FieldApply::Consumed);
    };
    match target {
        FIELD_ADD => {
            if items.len() > MAX_FIELD_INDEX {
                return Err(FieldLimit::Items);
            }
            let item = new_item(items, params.get(1).cloned());
            meter.charge(|| budget::push_delta(items, &item))?;
            array_at(store, name).push(item);
        }
        FIELD_REMOVE => {
            let index = index_param(params.get(1));
            meter.charge(|| budget::remove_delta(items, index))?;
            let items = array_at(store, name);
            if index < items.len() {
                items.remove(index);
            }
        }
        _ => reorder_item(
            array_at(store, name),
            index_param(params.get(1)),
            params.get(2).and_then(Value::as_i64).unwrap_or(0),
        ),
    }
    Ok(FieldApply::Consumed)
}

fn array_at<'a>(store: &'a mut Value, path: &str) -> &'a mut Vec<Value> {
    get_path_mut(store, path)
        .and_then(Value::as_array_mut)
        .expect("collection target was resolved as an array before the write")
}

fn new_item(items: &[Value], item: Option<Value>) -> Value {
    let key = next_item_key(items);
    match item {
        Some(Value::String(kind)) => json!({"id": key, "kind": kind}),
        Some(Value::Object(mut object)) => {
            object.entry("id").or_insert_with(|| json!(key));
            Value::Object(object)
        }
        Some(value) => value,
        None => json!({"id": key}),
    }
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

fn reorder_item(items: &mut [Value], index: usize, direction: i64) {
    let next = index as i64 + direction;
    if next < 0 || next >= items.len() as i64 || index >= items.len() {
        return;
    }
    items.swap(index, next as usize);
}

fn step(
    store: &mut Value,
    name: &str,
    delta: i64,
    meter: &mut Meter<'_>,
) -> Result<(), FieldLimit> {
    let current = get_path(store, name).and_then(Value::as_i64).unwrap_or(0);
    write_path(
        store,
        name,
        json!(current.saturating_add(delta).max(0)),
        meter,
    )
}

pub fn get_path<'a>(store: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = store;
    for segment in path.split('.') {
        current = match current {
            Value::Object(object) => object.get(segment)?,
            Value::Array(items) => items.get(index(segment)?)?,
            _ => return None,
        };
    }
    Some(current)
}

fn get_path_mut<'a>(store: &'a mut Value, path: &str) -> Option<&'a mut Value> {
    let mut current = store;
    for segment in path.split('.') {
        current = match current {
            Value::Object(object) => object.get_mut(segment)?,
            Value::Array(items) => items.get_mut(index(segment)?)?,
            _ => return None,
        };
    }
    Some(current)
}

/// 写入前先按结构上限与字节预算判定，判定通过才动 store：被拒时 store 未被改写。
fn write_path(
    store: &mut Value,
    path: &str,
    value: Value,
    meter: &mut Meter<'_>,
) -> Result<(), FieldLimit> {
    if !path.contains('.') {
        meter.charge(|| budget::set_key_delta(store, path, &value))?;
        object_mut(store).insert(path.to_string(), value);
        return Ok(());
    }
    let segments: Vec<&str> = path.split('.').collect();
    if !path_within_limits(&segments) {
        return Err(FieldLimit::Path);
    }
    meter.charge(|| budget::set_path_delta(store, &segments, &value))?;
    let mut current = store;
    for (position, segment) in segments.iter().enumerate() {
        let last = position + 1 == segments.len();
        if last {
            match current {
                Value::Object(object) => {
                    object.insert((*segment).to_string(), value);
                }
                Value::Array(items) => {
                    if let Some(slot) = index(segment).and_then(|offset| items.get_mut(offset)) {
                        *slot = value;
                    }
                }
                _ => {}
            }
            return Ok(());
        }
        let next_is_index = index(segments[position + 1]).is_some();
        current = descend(current, segment, next_is_index);
    }
    Ok(())
}

/// 判定只看路径本身，一次分配都不做：段数、单个下标与全路径可新建元素总数同时成立才放行。
/// 元素总数按下标上界估算而不查现有长度，宁可多拒也不在遍历途中半路失败留下改了一半的 store。
fn path_within_limits(segments: &[&str]) -> bool {
    if segments.len() > MAX_FIELD_PATH_SEGMENTS {
        return false;
    }
    let mut growth = 0_usize;
    for segment in segments {
        let Some(offset) = index(segment) else {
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
    if let Some(offset) = index(segment) {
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
