//! `$field.add`、`$field.append`、`$field.remove`、`$field.reorder`：集合字段名与 `field:` 路径同构，
//! 嵌套 Repeater、TagsInput 的名字带作用域前缀，按 `.` 分段定位。

use super::budget::{self, index, FieldLimit, Meter};
use super::merge::{indices_exist, merged_array, CollectionBase};
use super::reference::detach;
use super::{
    get_path, get_path_mut, path_within_limits, write_path, FieldApply, FIELD_ADD, FIELD_APPEND,
    FIELD_REMOVE, FIELD_REORDER,
};
use crate::MAX_FIELD_INDEX;
use serde_json::{json, Value};

/// 参数不成立的调用在建立数组之前整条丢弃。
pub(super) fn params_valid(target: &str, params: &[Value]) -> bool {
    match target {
        FIELD_REMOVE => index_param(params.get(1)).is_some(),
        FIELD_REORDER => {
            index_param(params.get(1)).is_some() && params.get(2).and_then(Value::as_i64).is_some()
        }
        FIELD_APPEND => params.get(1).is_some_and(Value::is_array),
        _ => true,
    }
}

/// 下标只认非负整数或纯数字串，与路径段同一规则：解析不了的下标不能落到第一个条目上。
fn index_param(value: Option<&Value>) -> Option<usize> {
    match value? {
        Value::Number(number) => usize::try_from(number.as_u64()?).ok(),
        Value::String(text) => index(text),
        _ => None,
    }
}

pub(super) fn apply_collection(
    store: &mut Value,
    target: &str,
    name: &str,
    params: &[Value],
    base: &CollectionBase<'_>,
    meter: &mut Meter<'_>,
) -> Result<FieldApply, FieldLimit> {
    let segments: Vec<&str> = name.split('.').collect();
    if segments.len() > 1 && !path_within_limits(&segments) {
        return Err(FieldLimit::Path);
    }
    // 新条目没有组件 state 可绑，客户端参数里的引用标记不成立。
    let param = params.get(1).cloned().and_then(detach);
    let Some(items) = get_path(store, name).and_then(Value::as_array) else {
        // 目标数组不存在时 remove 与 reorder 没有作用对象；add 与 append 只新建末段数组，不在途中的已有数组里补元素。
        if matches!(target, FIELD_ADD | FIELD_APPEND) && indices_exist(store, &segments) {
            let Some(fresh) = additions(target, &[], param) else {
                return Ok(FieldApply::Dropped);
            };
            if fresh.len() > MAX_FIELD_INDEX + 1 {
                return Err(FieldLimit::Items);
            }
            write_path(store, name, Value::Array(fresh), meter)?;
        }
        return Ok(FieldApply::Consumed);
    };
    let index = index_param(params.get(1)).unwrap_or_default();
    match target {
        FIELD_ADD | FIELD_APPEND => {
            // 引用组件 state 的条目在 store 里只有引用标记，新条目的 id 要避开它们解析后的 id。
            let resolved = match target {
                FIELD_ADD => merged_array(base.state(), store, name).unwrap_or_default(),
                _ => Vec::new(),
            };
            let Some(fresh) = additions(target, &resolved, param) else {
                return Ok(FieldApply::Dropped);
            };
            if items.len() + fresh.len() > MAX_FIELD_INDEX + 1 {
                return Err(FieldLimit::Items);
            }
            meter.charge(|| budget::append_delta(items, &fresh))?;
            array_at(store, name).extend(fresh);
        }
        FIELD_REMOVE => {
            meter.charge(|| budget::remove_delta(items, index))?;
            let items = array_at(store, name);
            if index < items.len() {
                items.remove(index);
            }
        }
        _ => reorder_item(
            array_at(store, name),
            index,
            params.get(2).and_then(Value::as_i64).unwrap_or(0),
        ),
    }
    Ok(FieldApply::Consumed)
}

/// 追加到末尾的新元素：add 补一个带 id 的条目，append 原样接上参数数组；append 的参数里有引用时整条不成立。
fn additions(target: &str, resolved: &[Value], param: Option<Value>) -> Option<Vec<Value>> {
    match (target, param) {
        (FIELD_APPEND, Some(Value::Array(items))) => Some(items),
        (FIELD_APPEND, _) => None,
        (_, param) => Some(vec![new_item(resolved, param)]),
    }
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
