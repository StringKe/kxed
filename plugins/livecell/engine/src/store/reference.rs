//! store 数组里引用组件 state 条目的 `$ref` 标记。形态、绑定与计账规则见 docs/LIVECELL.md 7.1。

use super::budget::json_len;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::hash::BuildHasher;
use std::sync::OnceLock;

pub(crate) const ITEM_REF: &str = "$ref";
const KEY: &str = "key";
const FINGERPRINT: &str = "fp";
/// 绑定条目的序列化长度，只存在于服务端 store，快照里去掉。
const BYTES: &str = "bytes";

/// 条目身份：`id` 优先，其次 `key`，只认字符串与整数。Repeater 与 Builder 的 morph key 用同一规则。
pub fn item_key(item: &Value) -> Option<String> {
    identity(item).map(|id| match id {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    })
}

/// 集合按钮随 `$field.remove`、`$field.reorder` 与 `$field.duplicate` 发出的条目身份：对象按 `item_key`
/// 的规则写成 `{"id": …}` 或 `{"key": …}`，字符串、数字与布尔就是它自己；其余没有身份，只能按位置。
pub fn item_identity(item: &Value) -> Option<Value> {
    match item {
        Value::Object(fields) => {
            let id = identity(item)?;
            let name = if fields.get("id") == Some(id) {
                "id"
            } else {
                KEY
            };
            Some(Value::Object(Map::from_iter([(
                name.to_string(),
                id.clone(),
            )])))
        }
        Value::String(_) | Value::Number(_) | Value::Bool(_) => Some(item.clone()),
        _ => None,
    }
}

fn identity(item: &Value) -> Option<&Value> {
    let fields = item.as_object()?;
    ["id", KEY].into_iter().find_map(|name| {
        fields.get(name).filter(|id| match id {
            Value::String(_) => true,
            Value::Number(number) => number.is_i64() || number.is_u64(),
            _ => false,
        })
    })
}

/// 进程内随机密钥的 SipHash：指纹不可逆，页面没有渲染的字段不能从它反推。
fn fingerprint(item: &Value) -> String {
    static KEYS: OnceLock<std::hash::RandomState> = OnceLock::new();
    let bytes = serde_json::to_vec(item).expect("component state serializes");
    format!(
        "{:016x}",
        KEYS.get_or_init(Default::default).hash_one(bytes)
    )
}

enum Marker<'a> {
    Key(&'a Value),
    Print(&'a str),
    Invalid,
}

fn marker(item: &Value) -> Option<Marker<'_>> {
    let target = item.as_object()?.get(ITEM_REF)?;
    let Some(fields) = target.as_object() else {
        return Some(Marker::Invalid);
    };
    Some(match (fields.get(KEY), fields.get(FINGERPRINT)) {
        (Some(key), None) => Marker::Key(key),
        (None, Some(Value::String(print))) => Marker::Print(print),
        _ => Marker::Invalid,
    })
}

pub(super) fn contains_marker(value: &Value) -> bool {
    match value {
        Value::Object(fields) => {
            fields.contains_key(ITEM_REF) || fields.values().any(contains_marker)
        }
        Value::Array(items) => items.iter().any(contains_marker),
        _ => false,
    }
}

/// 组件 state 数组在 store 里的初始形态。身份唯一的条目写 key 引用，其余对象与数组写指纹引用，
/// 标量就是集合字段渲染出来的取值，按值拷入。
pub(super) fn references(base: &[Value]) -> Vec<Value> {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for id in base.iter().filter_map(identity) {
        *seen.entry(id.to_string()).or_default() += 1;
    }
    base.iter()
        .map(|item| {
            let bytes = json_len(item);
            match identity(item) {
                Some(id) if seen.get(&id.to_string()) == Some(&1) => {
                    json!({ ITEM_REF: { KEY: id, BYTES: bytes } })
                }
                _ if item.is_object() || item.is_array() => {
                    json!({ ITEM_REF: { FINGERPRINT: fingerprint(item), BYTES: bytes } })
                }
                _ => item.clone(),
            }
        })
        .collect()
}

/// 一个 store 数组里每个元素绑定的组件 state 条目，元素不是引用时为 None。任一引用找不到条目，
/// 或同一条目被引用第二次，整份数组都不成立。
pub(super) fn bind<'a>(base: &'a [Value], items: &[Value]) -> Option<Vec<Option<&'a Value>>> {
    let mut index = None;
    items
        .iter()
        .map(|item| match marker(item) {
            None => Some(None),
            Some(marker) => index
                .get_or_insert_with(|| Index::new(base))
                .take(marker)
                .map(Some),
        })
        .collect()
}

struct Index<'a> {
    base: &'a [Value],
    /// 身份到下标；身份重复的条目记 None，被引用过一次后同样记 None。
    keys: BTreeMap<String, Option<usize>>,
    keyed: Vec<bool>,
    prints: Option<BTreeMap<String, Vec<usize>>>,
}

impl<'a> Index<'a> {
    fn new(base: &'a [Value]) -> Self {
        let ids: Vec<Option<String>> = base
            .iter()
            .map(|item| identity(item).map(Value::to_string))
            .collect();
        let mut keys = BTreeMap::new();
        for (offset, id) in ids.iter().enumerate() {
            if let Some(id) = id {
                keys.entry(id.clone())
                    .and_modify(|slot| *slot = None)
                    .or_insert(Some(offset));
            }
        }
        let keyed = ids
            .iter()
            .map(|id| {
                id.as_ref()
                    .is_some_and(|id| keys.get(id).is_some_and(Option::is_some))
            })
            .collect();
        Self {
            base,
            keys,
            keyed,
            prints: None,
        }
    }

    fn take(&mut self, marker: Marker<'_>) -> Option<&'a Value> {
        let offset = match marker {
            Marker::Key(key) => self.keys.get_mut(&key.to_string())?.take()?,
            Marker::Print(print) => self.prints().get_mut(print)?.pop()?,
            Marker::Invalid => return None,
        };
        self.base.get(offset)
    }

    /// 只有写成指纹引用的条目参与指纹匹配，与 `references` 的分流一致。
    fn prints(&mut self) -> &mut BTreeMap<String, Vec<usize>> {
        let (base, keyed) = (self.base, &self.keyed);
        self.prints.get_or_insert_with(|| {
            let mut prints: BTreeMap<String, Vec<usize>> = BTreeMap::new();
            for (offset, item) in base.iter().enumerate().rev() {
                if !keyed[offset] && (item.is_object() || item.is_array()) {
                    prints.entry(fingerprint(item)).or_default().push(offset);
                }
            }
            prints
        })
    }
}

/// 计账额外部分：每条引用按它绑定条目的序列化长度计入 store 预算。引用元素自身也计入，
/// 单个元素的账面长度才与它在数组里被计的份额相等，删除或替换元素时的增量不漂移。
pub(super) fn pinned(value: &Value) -> usize {
    match value {
        Value::Array(items) => items.iter().map(pinned).fold(0, usize::saturating_add),
        Value::Object(fields) => {
            let bytes = fields
                .get(ITEM_REF)
                .and_then(|target| target.get(BYTES))
                .and_then(Value::as_u64)
                .map_or(0, |bytes| usize::try_from(bytes).unwrap_or(usize::MAX));
            fields
                .values()
                .map(pinned)
                .fold(bytes, usize::saturating_add)
        }
        _ => 0,
    }
}

/// 快照去掉 `bytes`：它是组件条目的序列化长度，页面没有渲染的字段会从长度里透出来。
pub(crate) fn snapshot(store: &Value) -> Option<Value> {
    if !contains_marker(store) {
        return None;
    }
    let mut snapshot = store.clone();
    strip_bytes(&mut snapshot);
    Some(snapshot)
}

fn strip_bytes(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            if let Some(Value::Object(target)) = fields.get_mut(ITEM_REF) {
                target.remove(BYTES);
            }
            fields.values_mut().for_each(strip_bytes);
        }
        Value::Array(items) => items.iter_mut().for_each(strip_bytes),
        _ => {}
    }
}

/// 客户端写入值里的引用按写入位置的组件 state 重新绑定并重算 `bytes`。`allows` 判定该路径上的
/// 集合是否由页面渲染；绑不上的数组整份丢弃，数组元素之外的 `$ref` 键直接去掉。
pub(super) struct Rebind<'a> {
    pub(super) allows: &'a dyn Fn(&str) -> bool,
}

impl Rebind<'_> {
    pub(super) fn value(&self, value: Value, base: Option<&Value>, path: &str) -> Option<Value> {
        match value {
            Value::Array(items) => self
                .array(items, base.and_then(Value::as_array), path)
                .map(Value::Array),
            Value::Object(mut fields) => {
                fields.remove(ITEM_REF);
                Some(Value::Object(self.fields(fields, base, path)))
            }
            scalar => Some(scalar),
        }
    }

    fn fields(
        &self,
        fields: Map<String, Value>,
        base: Option<&Value>,
        path: &str,
    ) -> Map<String, Value> {
        fields
            .into_iter()
            .filter_map(|(key, child)| {
                let child_base = base
                    .and_then(Value::as_object)
                    .and_then(|base| base.get(&key));
                let child = self.value(child, child_base, &format!("{path}.{key}"))?;
                Some((key, child))
            })
            .collect()
    }

    fn array(
        &self,
        items: Vec<Value>,
        base: Option<&Vec<Value>>,
        path: &str,
    ) -> Option<Vec<Value>> {
        let bound = if items.iter().any(|item| marker(item).is_some()) {
            if !(self.allows)(path) {
                return None;
            }
            bind(base?, &items)?
        } else {
            vec![None; items.len()]
        };
        items
            .into_iter()
            .zip(bound)
            .enumerate()
            .map(|(offset, (item, target))| {
                let path = format!("{path}.{offset}");
                let (target, mut fields) = match (target, item) {
                    (Some(target), Value::Object(fields)) => (target, fields),
                    (_, item) => return self.value(item, None, &path),
                };
                let mut reference = fields.remove(ITEM_REF)?;
                let reference_fields = reference.as_object_mut()?;
                reference_fields.retain(|name, _| name == KEY || name == FINGERPRINT);
                reference_fields.insert(BYTES.to_string(), json!(json_len(target)));
                let mut fields = self.fields(fields, Some(target), &path);
                fields.insert(ITEM_REF.to_string(), reference);
                Some(Value::Object(fields))
            })
            .collect()
    }
}

/// 没有组件 state 可绑的位置：引用一律不成立。
pub(super) fn detach(value: Value) -> Option<Value> {
    Rebind { allows: &|_| false }.value(value, None, "")
}
