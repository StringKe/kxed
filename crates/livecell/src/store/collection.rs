//! `$field.add`、`$field.append`、`$field.remove`、`$field.reorder`、`$field.toggle`：集合字段名与 `field:` 路径同构，嵌套 Repeater、TagsInput 的名字带作用域前缀，按 `.` 分段定位。

use super::budget::{self, FieldLimit, Meter, index};
use super::identity;
use super::merge::{CollectionBase, base_at, indices_exist, merged_array};
use super::merged_ids::merged_ids;
use super::reference::detach;
use super::{
    FIELD_ADD, FIELD_APPEND, FIELD_DATE, FIELD_DUPLICATE, FIELD_REMOVE, FIELD_REORDER,
    FIELD_TOGGLE, FieldApply, get_path, get_path_mut, path_fits_limits, write_path,
};
use crate::MAX_FIELD_INDEX;
use serde_json::{Value, json};
use std::collections::HashSet;

/// 参数不成立的调用在建立数组之前整条丢弃。
pub(super) fn params_valid(target: &str, params: &[Value]) -> bool {
    match target {
        FIELD_REMOVE | FIELD_DUPLICATE => index_param(params.get(1)).is_some(),
        FIELD_REORDER => {
            index_param(params.get(1)).is_some() && params.get(2).and_then(Value::as_i64).is_some()
        }
        FIELD_APPEND => params.get(1).is_some_and(Value::is_array),
        FIELD_TOGGLE => params.get(1).and_then(scalar_text).is_some(),
        FIELD_DATE => params
            .get(1)
            .and_then(Value::as_str)
            .is_some_and(super::date::is_date),
        _ => true,
    }
}

/// 下标只认非负整数或纯数字串，与路径段同一规则：解析不了的下标不能落到第一个条目上。
pub(super) fn index_param(value: Option<&Value>) -> Option<usize> {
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
    if segments.len() > 1 && !path_fits_limits(&segments) {
        return Err(FieldLimit::Path);
    }
    let expect = match target {
        FIELD_REMOVE => params.get(2),
        FIELD_REORDER => params.get(3),
        _ => None,
    };
    let max_id = if target == FIELD_ADD || expect.is_some_and(by_id) {
        pin(store, name, base, meter)?
    } else {
        0
    };
    // 新条目没有组件 state 可绑，客户端参数里的引用标记不成立。
    let param = params.get(1).cloned().and_then(detach);
    let Some(items) = get_path(store, name).and_then(Value::as_array) else {
        // 目标数组不存在时 remove 与 reorder 没有作用对象；add 与 append 只新建末段数组，不在途中的已有数组里补元素。
        if matches!(target, FIELD_ADD | FIELD_APPEND) && indices_exist(store, &segments) {
            let Some(fresh) = additions(target, 0, param) else {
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
    let index = match expect {
        None => index,
        Some(expect) => match locate(store, name, index, expect, base) {
            Some(found) => found,
            None => return Ok(FieldApply::Dropped),
        },
    };
    match target {
        FIELD_ADD | FIELD_APPEND => {
            // 引用组件 state 的条目在 store 里只有引用标记，新条目的 id 要避开它们解析后的 id。
            let Some(fresh) = additions(target, max_id, param) else {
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

/// 切换一个标量在集合里的有无。已有取值按应用时的合并视图算，参数只带被点的那一项：
/// 同一次渲染上先后点两项，第二项落在第一项的结果上。合并视图里的单个标量按一项计。
/// 第三个参数是独占取值的列表：加入其中一个会清掉其余取值，加入其他取值会清掉它们。它来自浏览器，只影响这个字段自己的取值。
pub(super) fn toggle(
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
    let Some(value) = params.get(1) else {
        return Ok(FieldApply::Dropped);
    };
    if !indices_exist(store, &segments) {
        return Ok(FieldApply::Dropped);
    }
    let current = get_path(store, name)
        .or_else(|| base_at(base.state(), store, &segments))
        .cloned();
    // 按合并视图的取值比较，写回 store 里的原始形态：整组选项写入留下的指纹引用不能被当成另一个值。
    let mut items = match current {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(_)) => super::options::current(store, name, base),
        Some(item) if scalar_text(&item).is_some() => vec![(item.clone(), item)],
        Some(_) => return Ok(FieldApply::Dropped),
    };
    let before = items.len();
    items.retain(|(item, _)| !matches(value, item));
    if items.len() == before {
        let exclusive: HashSet<String> = params
            .get(2)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(scalar_text)
            .collect();
        if !exclusive.is_empty() {
            let is_exclusive =
                |item: &Value| scalar_text(item).is_some_and(|text| exclusive.contains(&text));
            if is_exclusive(value) {
                items.clear();
            } else {
                items.retain(|(item, _)| !is_exclusive(item));
            }
        }
        if items.len() > MAX_FIELD_INDEX {
            return Err(FieldLimit::Items);
        }
        items.push((value.clone(), value.clone()));
    }
    let items = items.into_iter().map(|(_, raw)| raw).collect();
    write_path(store, name, Value::Array(items), meter)?;
    Ok(FieldApply::Consumed)
}

/// 带身份参数的 remove 与 reorder 按身份在合并视图里找条目：同一次渲染上的第二次点击，下标已随第一次移位而身份不变。下标处的条目仍是它时直接用下标，找不到说明条目已不在。
pub(super) fn locate(
    store: &Value,
    name: &str,
    hint: usize,
    expect: &Value,
    base: &CollectionBase<'_>,
) -> Option<usize> {
    if let Some(id) = expect
        .as_object()
        .filter(|fields| fields.len() == 1)
        .and_then(|fields| fields.get("id"))
        .filter(|id| !id.is_null())
    {
        let ids = merged_ids(base.state(), store, name)?;
        return preferred(&ids, hint, |raw| {
            raw.as_ref().and_then(Option::as_deref) == Some(id)
        });
    }
    let items = merged_array(base.state(), store, name)?;
    preferred(&items, hint, |item| matches(expect, item))
}

fn preferred<T>(items: &[T], hint: usize, matches: impl Fn(&T) -> bool) -> Option<usize> {
    if items.get(hint).is_some_and(&matches) {
        Some(hint)
    } else {
        items.iter().position(matches)
    }
}

/// 标量按 SDUI 展示的文本比较，`1` 与 `"1"` 是同一项；对象按 `expect` 给出的每个键比较。
fn matches(expect: &Value, item: &Value) -> bool {
    match expect {
        Value::Object(keys) => item.as_object().is_some_and(|fields| {
            keys.iter()
                .all(|(key, value)| fields.get(key) == Some(value))
        }),
        scalar => scalar_text(scalar).is_some_and(|text| scalar_text(item) == Some(text)),
    }
}

pub(super) fn scalar_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

/// 追加到末尾的新元素：add 补一个带 id 的条目，append 原样接上参数数组；append 的参数里有引用时整条不成立。
fn additions(target: &str, max_id: u64, param: Option<Value>) -> Option<Vec<Value>> {
    match (target, param) {
        (FIELD_APPEND, Some(Value::Array(items))) => Some(items),
        (FIELD_APPEND, _) => None,
        (_, param) => Some(vec![new_item(max_id, param)?]),
    }
}

pub(super) fn array_at<'a>(store: &'a mut Value, path: &str) -> &'a mut Vec<Value> {
    get_path_mut(store, path)
        .and_then(Value::as_array_mut)
        .expect("collection target was resolved as an array before the write")
}

/// 需要新 `id` 而已有 `id` 里已经有 `u64::MAX` 时没有可用的整数，返回 None，新增整条丢弃。
fn new_item(max_id: u64, item: Option<Value>) -> Option<Value> {
    let item = match item {
        Some(Value::Object(object)) if object.contains_key("id") => Value::Object(object),
        Some(Value::String(kind)) => {
            let key = next_item_key(max_id)?;
            json!({"id": key, "kind": kind})
        }
        Some(Value::Object(mut object)) => {
            object.insert("id".to_string(), json!(next_item_key(max_id)?));
            Value::Object(object)
        }
        Some(value) => value,
        None => {
            let key = next_item_key(max_id)?;
            json!({"id": key})
        }
    };
    Some(item)
}

pub(super) fn next_item_key(max_id: u64) -> Option<String> {
    max_id.checked_add(1).map(|key| key.to_string())
}

/// 按 `{"id": ...}` 身份定位的调用。`{"token": ...}` 这类控件自带的身份不需要补 id。
pub(super) fn by_id(expect: &Value) -> bool {
    expect
        .as_object()
        .is_some_and(|keys| keys.contains_key("id"))
}

/// `add` 与按 id 定位的调用应用前给合并视图里没有 `id` 的对象条目补上 `item_identities` 算出的 id：按钮渲染时带的就是它，先补齐再定位、取新 id，同一次渲染上的后续按钮才对得上。
/// 返回合并视图中最大的整数 id。已有身份齐全时只读 id，不物化整份数组。
pub(super) fn pin(
    store: &mut Value,
    name: &str,
    base: &CollectionBase<'_>,
    meter: &mut Meter<'_>,
) -> Result<u64, FieldLimit> {
    let Some(items) = get_path(store, name).and_then(Value::as_array) else {
        return Ok(0);
    };
    let Some(raw) = merged_ids(base.state(), store, name) else {
        return Ok(0);
    };
    if items.len() != raw.len() || !raw.iter().any(|id| matches!(id, Some(None))) {
        return Ok(identity::max_raw(&raw));
    }
    let mut identified = items.clone();
    for ((slot, raw), id) in identified.iter_mut().zip(&raw).zip(identity::resolve(&raw)) {
        if let (Some(id), Value::Object(slot), Some(None)) = (id, slot, raw) {
            slot.insert("id".to_string(), id);
        }
    }
    write_path(store, name, Value::Array(identified), meter)?;
    Ok(merged_ids(base.state(), store, name)
        .as_deref()
        .map_or(0, identity::max_raw))
}

/// `direction` 是移动偏移量：按钮给 ±1，拖动给任意值，中间的条目整体让位。
fn reorder_item(items: &mut [Value], index: usize, direction: i64) {
    let Some(next) = isize::try_from(direction)
        .ok()
        .and_then(|by| index.checked_add_signed(by))
    else {
        return;
    };
    if index >= items.len() || next >= items.len() {
        return;
    }
    if index < next {
        items[index..=next].rotate_left(1);
    } else {
        items[next..=index].rotate_right(1);
    }
}
