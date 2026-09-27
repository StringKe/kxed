//! 按位置的 store 路径读写与路径级结构上限。路径里的身份段在进入这里之前已由 `address` 换成位置。

use super::budget::{self, index, FieldLimit, Meter};
use super::reference::ITEM_REF;
use crate::{MAX_FIELD_INDEX, MAX_FIELD_PATH_GROWTH, MAX_FIELD_PATH_SEGMENTS};
use serde_json::{json, Map, Value};

fn object_mut(store: &mut Value) -> &mut Map<String, Value> {
    if !store.is_object() {
        *store = json!({});
    }
    store.as_object_mut().expect("field store object")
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

pub(super) fn get_path_mut<'a>(store: &'a mut Value, path: &str) -> Option<&'a mut Value> {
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
pub(super) fn write_path(
    store: &mut Value,
    path: &str,
    value: Value,
    meter: &mut Meter<'_>,
) -> Result<(), FieldLimit> {
    if !path.contains('.') {
        if path == ITEM_REF {
            return Err(FieldLimit::Path);
        }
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
/// `$ref` 段会改写引用标记与它的计账长度，只有服务端能写。
pub(super) fn path_within_limits(segments: &[&str]) -> bool {
    if segments.len() > MAX_FIELD_PATH_SEGMENTS || segments.contains(&ITEM_REF) {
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
