//! 集合条目身份：按钮随 `$field.remove`、`$field.reorder` 与 `$field.duplicate` 发出的身份、morph key 与复制登记键。规则见 plugins/livecell/engine/docs/LIVECELL.md 7.2。

use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::HashMap;

/// 条目的原始 `id`：外层 None 表示条目不是对象，`Some(None)` 表示对象没有 `id`（缺席或 null）。
pub(super) type RawId<'v> = Option<Option<Cow<'v, Value>>>;

pub(super) fn raw_id(item: &Value) -> RawId<'_> {
    let id = item.as_object()?.get("id");
    Some(id.filter(|id| !id.is_null()).map(Cow::Borrowed))
}

/// 集合按钮发出的条目身份 `{"id": ...}`，取值规则见 `ids`；没有身份的条目为 None，按钮只带位置。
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

pub(super) fn ids(items: &[Value]) -> Vec<Option<Value>> {
    let raw: Vec<RawId<'_>> = items.iter().map(raw_id).collect();
    resolve(&raw)
}

/// 条目身份只认服务端给的 `id`（字符串或整数），不认 `key` 这类页面上可改的字段。
/// 没有 `id` 的对象取集合操作应用前会补给它的 id：数组里数字 `id` 的最大值之后按出现顺序递增，渲染与应用两侧对同一个数组算出同一个值。标量与其余条目没有身份。
pub(super) fn resolve(raw: &[RawId<'_>]) -> Vec<Option<Value>> {
    let mut next = max_raw(raw);
    raw.iter()
        .map(|id| match id.as_ref()? {
            None => {
                next = next.checked_add(1)?;
                Some(Value::String(next.to_string()))
            }
            Some(id) if is_key(id) => Some(Value::clone(id)),
            Some(_) => None,
        })
        .collect()
}

/// 对象条目没有 `id`，集合操作应用前要补上。
pub(super) fn lacks_id(item: &Value) -> bool {
    matches!(raw_id(item), Some(None))
}

/// 数组里能读成非负整数的 `id` 的最大值，没有时为 0。
pub(super) fn max_id(items: &[Value]) -> u64 {
    let raw: Vec<RawId<'_>> = items.iter().map(raw_id).collect();
    max_raw(&raw)
}

pub(super) fn max_raw(raw: &[RawId<'_>]) -> u64 {
    raw.iter()
        .filter_map(|id| match id.as_ref()?.as_deref()? {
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
    let raw: Vec<RawId<'_>> = items.iter().map(raw_id).collect();
    let texts = texts(&raw);
    let own = texts.get(offset)?.as_deref()?;
    let unique = texts
        .iter()
        .filter(|other| other.as_deref() == Some(own))
        .count()
        == 1;
    unique.then(|| segment(own)).flatten()
}

/// 每个条目的身份寻址段，规则同 `item_segment`；整组一次计数判唯一。
pub(super) fn item_segments(items: &[Value]) -> Vec<Option<String>> {
    let raw: Vec<RawId<'_>> = items.iter().map(raw_id).collect();
    let texts = texts(&raw);
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for own in texts.iter().flatten() {
        *counts.entry(own.as_str()).or_default() += 1;
    }
    texts
        .iter()
        .map(|own| {
            let own = own.as_deref()?;
            (counts.get(own) == Some(&1))
                .then(|| segment(own))
                .flatten()
        })
        .collect()
}

/// 锁定比对用的身份段：身份重复时同样给出。登记时唯一的身份之后变重复，是写入造出了同 `id` 的条目，两条一起按锁定处理；否则写一个重复的 `id` 就能让锁定条目退回按位置比对。
pub(super) fn lock_segment(raw: &[RawId<'_>], offset: usize) -> Option<String> {
    let own = match raw.get(offset)?.as_ref()? {
        // 与 `resolve` 相同：缺 id 的条目按出现顺序接在最大数字 id 之后。
        None => {
            let before = raw[..offset]
                .iter()
                .filter(|id| matches!(id, Some(None)))
                .count();
            let step = u64::try_from(before).ok()?.checked_add(1)?;
            max_raw(raw).checked_add(step)?.to_string()
        }
        Some(id) if is_key(id) => text(id)?,
        Some(_) => return None,
    };
    segment(&own)
}

/// 身份文本为 `id` 的唯一条目的位置；不存在或不唯一时为 None。
pub(super) fn position(items: &[Value], id: &str) -> Option<usize> {
    let raw: Vec<RawId<'_>> = items.iter().map(raw_id).collect();
    let texts = texts(&raw);
    let mut found = texts
        .iter()
        .enumerate()
        .filter(|(_, text)| text.as_deref() == Some(id));
    let (at, _) = found.next()?;
    found.next().is_none().then_some(at)
}

fn texts(raw: &[RawId<'_>]) -> Vec<Option<String>> {
    resolve(raw)
        .iter()
        .map(|id| id.as_ref().and_then(text))
        .collect()
}

fn segment(own: &str) -> Option<String> {
    (!own.is_empty() && !own.contains('.')).then(|| format!("{ITEM_SEGMENT}{own}"))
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
