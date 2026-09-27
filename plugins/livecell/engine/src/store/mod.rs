//! 字段值存储：wire 侧 `$field.*` 操作名、store 写入判定与敏感路径登记。
//! runtime 只认识路径与 JSON 值，字段与布局类型属于上层 schema crate。

mod budget;
mod collection;
mod merge;
mod reference;
pub mod rendered;
pub mod sensitive;
#[cfg(test)]
mod tests;
mod view;

use crate::{
    ComponentEvent, ComponentOperation, MAX_FIELD_INDEX, MAX_FIELD_PATH_GROWTH,
    MAX_FIELD_PATH_SEGMENTS,
};
use budget::{index, Meter};
pub(crate) use budget::{json_len, FieldLimit, EMPTY_STORE_BYTES};
use collection::apply_collection;
pub use merge::merge_schema;
pub(crate) use merge::CollectionBase;
pub use reference::item_key;
pub(crate) use reference::snapshot;
use reference::ITEM_REF;
use serde_json::{json, Map, Value};
use std::borrow::Cow;
pub use view::FieldView;

pub const FIELD_ADD: &str = "$field.add";
pub const FIELD_APPEND: &str = "$field.append";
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
    /// 写入依赖的组件条目已不匹配、目标是页面没有按视图渲染的组件 state 数组，或调用参数不成立
    /// （例如解析不了的下标）：store 未被改写，页面继续显示原值。
    Dropped,
}

pub fn apply_field_operation(store: &mut Value, event: &ComponentEvent) -> FieldApply {
    apply_field_operation_with(store, event, &CollectionBase::empty())
}

/// 与 `apply_field_operation` 相同，但下标写入与集合操作之前先按 `base` 建立 store 里缺的数组。
pub(crate) fn apply_field_operation_with(
    store: &mut Value,
    event: &ComponentEvent,
    base: &CollectionBase<'_>,
) -> FieldApply {
    apply(store, event, base, &mut Meter::unbounded()).unwrap_or(FieldApply::Rejected)
}

/// page store 的计账写入：`used` 是当前 store 的账面长度（`budget::charged_len`），写入后仍不超过 `limit`
/// 才落地；数组元素数另受 `MAX_FIELD_INDEX` 约束。操作被拒时只保留已物化的数组，它不改变渲染视图。
pub(crate) fn apply_field_operation_within(
    store: &mut Value,
    used: &mut usize,
    limit: usize,
    event: &ComponentEvent,
    base: &CollectionBase<'_>,
) -> Result<FieldApply, FieldLimit> {
    apply(store, event, base, &mut Meter::bounded(used, limit))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Write {
    /// `field:` 路径：沿用浏览器 setPath 合同，下标越界时补齐。
    Value,
    Collection,
    /// 条目内控件的写入：名字里的下标都来自渲染过的条目，不允许补出新条目。
    Scoped,
}

/// 每种字段操作实际写入的 store 路径，集合物化与下标判定都以它为准。
fn write_target(event: &ComponentEvent) -> Option<(Cow<'_, str>, Write)> {
    let params = match &event.operation {
        ComponentOperation::Update { .. } => {
            return field_path(&event.target).map(|path| (Cow::Borrowed(path), Write::Value))
        }
        ComponentOperation::Call { params, .. } => params,
    };
    let name = params
        .first()
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())?;
    match event.target.as_str() {
        FIELD_ADD | FIELD_APPEND | FIELD_REMOVE | FIELD_REORDER => {
            Some((Cow::Borrowed(name), Write::Collection))
        }
        FIELD_SELECT | FIELD_NEXT | FIELD_PREV => Some((Cow::Borrowed(name), Write::Scoped)),
        FIELD_LOAD_MORE => Some((Cow::Owned(format!("{name}:page")), Write::Scoped)),
        _ => None,
    }
}

fn apply(
    store: &mut Value,
    event: &ComponentEvent,
    base: &CollectionBase<'_>,
    meter: &mut Meter<'_>,
) -> Result<FieldApply, FieldLimit> {
    let Some((path, write)) = write_target(event) else {
        return Ok(FieldApply::Ignored);
    };
    if let ComponentOperation::Call { params, .. } = &event.operation {
        if !collection::params_valid(&event.target, params) {
            return Ok(FieldApply::Dropped);
        }
    }
    if !merge::materialize(store, &path, write == Write::Collection, base, meter)? {
        return Ok(FieldApply::Dropped);
    }
    if write == Write::Scoped {
        let segments: Vec<&str> = path.split('.').collect();
        if segments.len() > 1 && !path_within_limits(&segments) {
            return Err(FieldLimit::Path);
        }
        if !merge::indices_exist(store, &segments) {
            return Ok(FieldApply::Dropped);
        }
    }
    match &event.operation {
        ComponentOperation::Update { value } => {
            let Some(value) = rebind(store, &path, value.clone(), base) else {
                return Ok(FieldApply::Dropped);
            };
            write_path(store, &path, value, meter)?;
            Ok(FieldApply::Written)
        }
        ComponentOperation::Call { params, .. } => {
            apply_call(store, &event.target, &path, params, base, meter)
        }
    }
}

fn apply_call(
    store: &mut Value,
    target: &str,
    path: &str,
    params: &[Value],
    base: &CollectionBase<'_>,
    meter: &mut Meter<'_>,
) -> Result<FieldApply, FieldLimit> {
    match target {
        FIELD_ADD | FIELD_APPEND | FIELD_REMOVE | FIELD_REORDER => {
            return apply_collection(store, target, path, params, base, meter)
        }
        FIELD_SELECT => {
            let value = params.get(1).cloned().unwrap_or(Value::Null);
            let Some(value) = rebind(store, path, value, base) else {
                return Ok(FieldApply::Dropped);
            };
            write_path(store, path, value, meter)?
        }
        FIELD_NEXT => step(store, path, 1, params.get(1), meter)?,
        FIELD_PREV => step(store, path, -1, params.get(1), meter)?,
        FIELD_LOAD_MORE => {
            let page = get_path(store, path).and_then(Value::as_u64).unwrap_or(0);
            write_path(store, path, json!(page.saturating_add(1)), meter)?;
        }
        _ => return Ok(FieldApply::Ignored),
    }
    Ok(FieldApply::Consumed)
}

fn field_path(target: &str) -> Option<&str> {
    target.strip_prefix("field:")
}

/// 客户端值里的引用按写入位置重新绑定。整元素写入会换掉数组里的一项，旁边的引用
/// 是否重复只有整份数组能判定，因此那里的引用一律不成立。
fn rebind(store: &Value, path: &str, value: Value, base: &CollectionBase<'_>) -> Option<Value> {
    if !reference::contains_marker(&value) {
        return Some(value);
    }
    let segments: Vec<&str> = path.split('.').collect();
    let element = segments.last().and_then(|last| index(last)).is_some();
    let state = (!element)
        .then(|| merge::base_at(base.state(), store, &segments))
        .flatten();
    let allows = |path: &str| base.allows_references(path);
    reference::Rebind { allows: &allows }.value(value, state, path)
}

fn object_mut(store: &mut Value) -> &mut Map<String, Value> {
    if !store.is_object() {
        *store = json!({});
    }
    store.as_object_mut().expect("field store object")
}

/// store 没有步进记录时从页面渲染出的当前步起算：组件 state 与声明的 default 只有渲染方知道，
/// 从 0 起算会让停在第 2 步的向导按 Next 退回第 1 步。
fn step(
    store: &mut Value,
    name: &str,
    delta: i64,
    rendered: Option<&Value>,
    meter: &mut Meter<'_>,
) -> Result<(), FieldLimit> {
    let current = get_path(store, name)
        .and_then(Value::as_i64)
        .or_else(|| rendered.and_then(Value::as_i64))
        .unwrap_or(0);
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
fn path_within_limits(segments: &[&str]) -> bool {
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
