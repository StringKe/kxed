//! field store 的字节账：写入前按落点算出账面长度（`charged_len`）的精确增量，
//! 超出预算时整条操作拒绝且 store 不被改写。每个增量函数与 `mod.rs` 的写入语义逐步对应，
//! 只读取被替换的旧值与新值，不随 store 总体积线性增长。

use serde::Serialize;
use serde_json::Value;
use std::io;

/// store 写入被拒的原因：`Path` 来自路径结构上限，其余两项来自 page 级预算。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldLimit {
    Path,
    Bytes(usize),
    Items,
}

/// 空对象 `{}` 的序列化长度，也是新 page store 的初始账面。
pub(crate) const EMPTY_STORE_BYTES: usize = 2;

pub(super) struct Meter<'a> {
    account: Option<(&'a mut usize, usize)>,
}

impl<'a> Meter<'a> {
    pub(super) fn bounded(used: &'a mut usize, limit: usize) -> Self {
        Self {
            account: Some((used, limit)),
        }
    }

    pub(super) fn unbounded() -> Self {
        Self { account: None }
    }

    /// 未计账时不求增量；计账时 `used` 恒等于当前 store 的账面长度。
    pub(super) fn charge(&mut self, delta: impl FnOnce() -> isize) -> Result<(), FieldLimit> {
        let Some((used, limit)) = self.account.as_mut() else {
            return Ok(());
        };
        let next = usize::try_from(signed(**used).saturating_add(delta())).unwrap_or(0);
        if next > *limit {
            return Err(FieldLimit::Bytes(*limit));
        }
        **used = next;
        Ok(())
    }
}

/// 只认纯 ASCII 数字：`usize::from_str` 接受的 `+0` 在浏览器 `/^\d+$/` 下是对象键，两端会建出不同形状。
pub(super) fn index(segment: &str) -> Option<usize> {
    if segment.is_empty() || !segment.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    segment.parse::<usize>().ok()
}

/// `00`、`01` 这类带前导零的下标：`index` 把它们读成 0、1，按文本比对的锁定却认不出，浏览器 setPath 也不会生成。
pub(super) fn noncanonical_index(segment: &str) -> bool {
    segment.len() > 1 && segment.starts_with('0') && index(segment).is_some()
}

/// 多段路径写入的增量：沿现有结构走到第一个需要新建或替换的位置。
pub(super) fn set_path_delta(store: &Value, segments: &[&str], value: &Value) -> isize {
    let value_len = charged_len(value);
    let mut current = store;
    for (position, segment) in segments.iter().enumerate() {
        let rest = &segments[position + 1..];
        if rest.is_empty() {
            return match current {
                Value::Object(map) => slot_delta(map, segment, value_len),
                Value::Array(items) => match index(segment).and_then(|offset| items.get(offset)) {
                    Some(old) => signed(value_len) - signed(charged_len(old)),
                    None => 0,
                },
                _ => 0,
            };
        }
        let child = match (index(segment), current) {
            (Some(offset), Value::Array(items)) => items.get(offset),
            (None, Value::Object(map)) => map.get(*segment),
            _ => None,
        };
        match child {
            Some(child) => current = child,
            None => return diverge_delta(current, segment, fresh_len(rest, value_len)),
        }
    }
    0
}

/// 单段路径直接写进根对象，根不是对象时整体换成新对象。
pub(super) fn set_key_delta(store: &Value, key: &str, value: &Value) -> isize {
    let value_len = charged_len(value);
    match store {
        Value::Object(map) => slot_delta(map, key, value_len),
        other => signed(2 + entry_len(key, value_len)) - signed(charged_len(other)),
    }
}

pub(super) fn append_delta(items: &[Value], fresh: &[Value]) -> isize {
    fresh
        .iter()
        .enumerate()
        .map(|(offset, item)| signed(charged_len(item) + comma(items.len() + offset)))
        .fold(0, isize::saturating_add)
}

pub(super) fn remove_delta(items: &[Value], index: usize) -> isize {
    match items.get(index) {
        Some(item) => -signed(charged_len(item) + comma(items.len() - 1)),
        None => 0,
    }
}

/// 从对象里删掉一个键，与 `slot_delta` 新增一个键互逆。
pub(super) fn remove_key_delta(map: &serde_json::Map<String, Value>, key: &str) -> isize {
    match map.get(key) {
        Some(old) => -signed(entry_len(key, charged_len(old)) + comma(map.len() - 1)),
        None => 0,
    }
}

fn slot_delta(map: &serde_json::Map<String, Value>, key: &str, value_len: usize) -> isize {
    match map.get(key) {
        Some(old) => signed(value_len) - signed(charged_len(old)),
        None => signed(entry_len(key, value_len) + comma(map.len())),
    }
}

/// `current` 缺少下一段时 descend 的改写：补齐现有数组、替换错型节点或插入新键。
fn diverge_delta(current: &Value, segment: &str, child_len: usize) -> isize {
    match (index(segment), current) {
        (Some(offset), Value::Array(items)) => {
            let added = offset - items.len();
            signed(added * 2 + child_len + offset) - signed(items.len().saturating_sub(1))
        }
        (Some(offset), other) => {
            signed(fresh_array_len(offset, child_len)) - signed(charged_len(other))
        }
        (None, Value::Object(map)) => signed(entry_len(segment, child_len) + comma(map.len())),
        (None, other) => signed(2 + entry_len(segment, child_len)) - signed(charged_len(other)),
    }
}

/// 新建容器（类型由首段决定）在写完剩余路径后的长度。末段落在新建空数组上时越界不写入。
fn fresh_len(segments: &[&str], value_len: usize) -> usize {
    let Some((segment, rest)) = segments.split_first() else {
        return value_len;
    };
    match (index(segment), rest.is_empty()) {
        (Some(_), true) => 2,
        (Some(offset), false) => fresh_array_len(offset, fresh_len(rest, value_len)),
        (None, true) => 2 + entry_len(segment, value_len),
        (None, false) => 2 + entry_len(segment, fresh_len(rest, value_len)),
    }
}

/// 下标 `offset` 之前补 `offset` 个两字节空容器，共 `offset` 个逗号。
fn fresh_array_len(offset: usize, child_len: usize) -> usize {
    2 + offset * 3 + child_len
}

fn entry_len(key: &str, value_len: usize) -> usize {
    json_len(key) + 1 + value_len
}

fn comma(existing: usize) -> usize {
    usize::from(existing > 0)
}

fn signed(value: usize) -> isize {
    isize::try_from(value).unwrap_or(isize::MAX)
}

/// 账面长度：序列化长度加上每条引用绑定条目的长度，引用因此按展开后的体积占用预算。
pub(crate) fn charged_len(value: &Value) -> usize {
    json_len(value).saturating_add(super::reference::pinned(value))
}

pub(crate) fn json_len<T: Serialize + ?Sized>(value: &T) -> usize {
    try_json_len(value).expect("field store values always serialize")
}

/// 只计数不保留编码结果：只需要长度的判定不为一份 JSON 分配内存。
pub(crate) fn try_json_len<T: Serialize + ?Sized>(value: &T) -> serde_json::Result<usize> {
    let mut counter = Counter(0);
    serde_json::to_writer(&mut counter, value)?;
    Ok(counter.0)
}

struct Counter(usize);

impl io::Write for Counter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
