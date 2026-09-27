//! 集合条目身份：按钮随 `$field.remove`、`$field.reorder` 与 `$field.duplicate` 发出的身份、morph key
//! 与复制登记键。规则见 docs/LIVECELL.md 7.2。

use serde_json::{Map, Value};

/// 集合按钮发出的条目身份 `{"id": …}`，取值规则见 `ids`；没有身份的条目为 None，按钮只带位置。
pub fn item_identities(items: &[Value]) -> Vec<Option<Value>> {
    ids(items)
        .into_iter()
        .map(|id| id.map(|id| Value::Object(Map::from_iter([("id".to_string(), id)]))))
        .collect()
}

/// 条目的 morph key 与复制登记键：身份的文本，没有身份时是位置。
pub fn item_keys(items: &[Value]) -> Vec<String> {
    ids(items)
        .into_iter()
        .enumerate()
        .map(|(index, id)| match id {
            Some(Value::String(text)) => text,
            Some(other) => other.to_string(),
            None => index.to_string(),
        })
        .collect()
}

/// 条目身份只认服务端给的 `id`（字符串或整数），不认 `key` 这类页面上可改的字段。没有 `id`（缺席或 null）
/// 的对象取集合操作应用前会补给它的 id：数组里数字 `id` 的最大值之后按出现顺序递增，渲染与应用两侧
/// 对同一个数组算出同一个值。标量与其余条目没有身份。
pub(super) fn ids(items: &[Value]) -> Vec<Option<Value>> {
    let mut next = max_id(items);
    items
        .iter()
        .map(|item| match item.as_object()?.get("id") {
            None | Some(Value::Null) => {
                next = next.checked_add(1)?;
                Some(Value::String(next.to_string()))
            }
            Some(id) if is_key(id) => Some(id.clone()),
            Some(_) => None,
        })
        .collect()
}

/// 对象条目没有 `id`，集合操作应用前要补上。
pub(super) fn lacks_id(item: &Value) -> bool {
    item.as_object()
        .is_some_and(|fields| matches!(fields.get("id"), None | Some(Value::Null)))
}

/// 数组里能读成非负整数的 `id` 的最大值，没有时为 0。
pub(super) fn max_id(items: &[Value]) -> u64 {
    items
        .iter()
        .filter_map(|item| match item.get("id")? {
            Value::Number(number) => number.as_u64(),
            Value::String(text) => text.parse().ok(),
            _ => None,
        })
        .max()
        .unwrap_or(0)
}

/// 身份寻址段的前缀：`items.@3.note` 指身份为 `3` 的条目，与它此刻的位置无关。
pub const ITEM_SEGMENT: char = '@';

/// 第 `offset` 个条目的身份寻址段。身份在数组里不唯一、为空或含 `.` 时为 None，该条目只能按位置寻址。
pub(super) fn item_segment(items: &[Value], offset: usize) -> Option<String> {
    let texts: Vec<Option<String>> = ids(items)
        .iter()
        .map(|id| id.as_ref().and_then(text))
        .collect();
    let own = texts.get(offset)?.as_ref()?;
    let unique = texts
        .iter()
        .filter(|other| other.as_ref() == Some(own))
        .count()
        == 1;
    (unique && !own.is_empty() && !own.contains('.')).then(|| format!("{ITEM_SEGMENT}{own}"))
}

/// 身份文本为 `id` 的唯一条目的位置；不存在或不唯一时为 None。
pub(super) fn position(items: &[Value], id: &str) -> Option<usize> {
    let texts: Vec<Option<String>> = ids(items)
        .iter()
        .map(|id| id.as_ref().and_then(text))
        .collect();
    let mut found = texts
        .iter()
        .enumerate()
        .filter(|(_, text)| text.as_deref() == Some(id));
    let (at, _) = found.next()?;
    found.next().is_none().then_some(at)
}

fn text(id: &Value) -> Option<String> {
    match id {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

pub(super) fn is_key(id: &Value) -> bool {
    match id {
        Value::String(_) => true,
        Value::Number(number) => number.is_i64() || number.is_u64(),
        _ => false,
    }
}
