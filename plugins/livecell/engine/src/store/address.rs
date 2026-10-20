//! 条目作用域的名字按身份寻址：`items.@3.note` 在应用时换成合并视图里身份为 `3` 的条目此刻的位置。
//! 渲染到应用之间条目被删或移位时，按位置的名字会落到另一个条目上；身份找不到或不唯一时整条丢弃。
//! 渲染侧用 `item_path` 生成这种名字，规则见 docs/LIVECELL.md 7.2。

use super::budget::{index, FieldLimit, Meter};
use super::collection::identify;
use super::identity::{self, ITEM_SEGMENT};
use super::merge::{self, merged_array, CollectionBase};
use super::{field_path, rendered, write_target};
use crate::{ComponentEvent, ComponentOperation, MAX_FIELD_PATH_SEGMENTS};
use serde_json::Value;

/// 条目作用域字段的写入名字：途经数组的下标换成该条目的身份段。合并视图里还没有数组时按本次渲染已登记的
/// 声明值算身份；没有唯一身份的条目保留位置。
pub fn item_path(view: &Value, path: &str) -> String {
    let segments: Vec<&str> = path.split('.').collect();
    let mut current = Some(view);
    let mut named = Vec::with_capacity(segments.len());
    for (position, segment) in segments.iter().enumerate() {
        let offset = index(segment);
        let (text, next) = match (current, offset) {
            (Some(Value::Array(items)), Some(offset)) => {
                (identity::item_segment(items, offset), items.get(offset))
            }
            (Some(Value::Object(fields)), _) => (None, fields.get(*segment)),
            (None | Some(Value::Null), Some(offset)) if position > 0 => {
                let declared = rendered::declared(&segments[..position].join("."));
                let text = declared.and_then(|items| identity::item_segment(&items, offset));
                (text, None)
            }
            _ => (None, None),
        };
        named.push(text.unwrap_or_else(|| (*segment).to_string()));
        current = next;
    }
    named.join(".")
}

/// 按位置的路径换回 `item_path` 的身份形态，取数与 `locate` 相同，但只读：不物化数组、不补 id。
pub(super) fn identity_path(store: &Value, path: &str, base: &CollectionBase<'_>) -> String {
    let segments: Vec<&str> = path.split('.').collect();
    let named: Vec<String> = segments
        .iter()
        .enumerate()
        .map(|(position, segment)| {
            let text = index(segment).filter(|_| position > 0).and_then(|offset| {
                let prefix = segments[..position].join(".");
                let items = merged_array(base.state(), store, &prefix)
                    .or_else(|| base.declared(&prefix).map(<[Value]>::to_vec))?;
                identity::item_segment(&items, offset)
            });
            text.unwrap_or_else(|| (*segment).to_string())
        })
        .collect();
    named.join(".")
}

/// 把事件里的名字换成按位置的形态，后续判定与组件都只看到位置。返回 false 表示身份已找不到，整条丢弃。
pub(super) fn resolve_event(
    store: &mut Value,
    event: &mut ComponentEvent,
    base: &CollectionBase<'_>,
    meter: &mut Meter<'_>,
) -> Result<bool, FieldLimit> {
    if write_target(event).is_none() {
        return Ok(true);
    }
    let name = match &event.operation {
        ComponentOperation::Update { .. } => field_path(&event.target),
        ComponentOperation::Call { params, .. } => params.first().and_then(Value::as_str),
    };
    let Some(name) = name.filter(|name| addressed(name)).map(str::to_string) else {
        return Ok(true);
    };
    let Some(resolved) = resolve(store, &name, base, meter)? else {
        return Ok(false);
    };
    match &mut event.operation {
        ComponentOperation::Update { .. } => event.target = format!("field:{resolved}"),
        ComponentOperation::Call { params, .. } => params[0] = Value::String(resolved),
    }
    Ok(true)
}

/// 根段不在数组里，按普通键处理。
fn addressed(name: &str) -> bool {
    name.split('.')
        .skip(1)
        .any(|segment| segment.starts_with(ITEM_SEGMENT))
}

fn resolve(
    store: &mut Value,
    name: &str,
    base: &CollectionBase<'_>,
    meter: &mut Meter<'_>,
) -> Result<Option<String>, FieldLimit> {
    let segments: Vec<&str> = name.split('.').collect();
    if segments.len() > MAX_FIELD_PATH_SEGMENTS {
        return Err(FieldLimit::Path);
    }
    let mut resolved: Vec<String> = Vec::with_capacity(segments.len());
    for (position, segment) in segments.iter().enumerate() {
        let Some(id) = segment.strip_prefix(ITEM_SEGMENT).filter(|_| position > 0) else {
            resolved.push((*segment).to_string());
            continue;
        };
        let prefix = resolved.join(".");
        match locate(store, &prefix, id, base, meter)? {
            Some(at) => resolved.push(at.to_string()),
            None => return Ok(None),
        }
    }
    Ok(Some(resolved.join(".")))
}

/// 身份按渲染时同一规则在应用时的合并视图里找；命中的条目还没有 `id` 时先把补给它们的 id 写成 store 覆写，
/// 与带身份的 remove、reorder 一致，此后这个身份不随其余条目变化。
fn locate(
    store: &mut Value,
    prefix: &str,
    id: &str,
    base: &CollectionBase<'_>,
    meter: &mut Meter<'_>,
) -> Result<Option<usize>, FieldLimit> {
    let items = merged_array(base.state(), store, prefix)
        .or_else(|| base.declared(prefix).map(<[Value]>::to_vec));
    let Some(items) = items else {
        return Ok(None);
    };
    let Some(at) = identity::position(&items, id) else {
        return Ok(None);
    };
    if identity::lacks_id(&items[at]) {
        if !merge::materialize(store, prefix, true, base, meter)? {
            return Ok(None);
        }
        identify(store, prefix, base, meter)?;
    }
    Ok(Some(at))
}
