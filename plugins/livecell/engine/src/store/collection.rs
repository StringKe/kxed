//! `$field.add`、`$field.remove`、`$field.reorder`：集合字段名与 `field:` 路径同构，
//! 嵌套 Repeater、TagsInput 的名字带作用域前缀，按 `.` 分段定位。

use super::budget::{self, FieldLimit, Meter};
use super::merge::{indices_exist, merged_array, CollectionBase};
use super::reference::detach;
use super::{
    get_path, get_path_mut, index_param, path_within_limits, write_path, FieldApply, FIELD_ADD,
    FIELD_REMOVE,
};
use crate::MAX_FIELD_INDEX;
use serde_json::{json, Value};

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
        // 目标数组不存在时 remove 与 reorder 没有作用对象；add 只新建末段数组，不在途中的已有数组里补元素。
        if target == FIELD_ADD && indices_exist(store, &segments) {
            let fresh = vec![new_item(&[], param)];
            write_path(store, name, Value::Array(fresh), meter)?;
        }
        return Ok(FieldApply::Consumed);
    };
    match target {
        FIELD_ADD => {
            if items.len() > MAX_FIELD_INDEX {
                return Err(FieldLimit::Items);
            }
            // 引用组件 state 的条目在 store 里只有引用标记，新条目的 id 要避开它们解析后的 id。
            let resolved = merged_array(base.state(), store, name).unwrap_or_default();
            let item = new_item(&resolved, param);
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
