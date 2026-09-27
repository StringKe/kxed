//! field store 与组件 schema state 的合并视图，以及集合写入前在 store 里建立数组。
//! 对象逐层合并、数组与标量整值覆盖：store 只记客户端写过的路径，顶层覆盖会让
//! `profile.name` 的一次编辑抹掉 `profile` 下的其余字段。

use super::budget::{index, FieldLimit, Meter};
use super::declared::DeclaredCollections;
use super::{get_path, path_within_limits, write_path, FIELD_ADD, FIELD_REMOVE, FIELD_REORDER};
use crate::{ComponentEvent, ComponentOperation};
use serde_json::{json, Map, Value};
use std::cell::OnceCell;

/// store 数组元素引用组件 state 同一层数组的第几项。store 与它的快照只带下标，
/// 不带组件 state 里的取值：页面没有渲染的键不能经快照下发到浏览器。
pub(crate) const ITEM_REF: &str = "$ref";

/// 集合写入的来源：组件 state 按需读取一次，声明值取自最近一次渲染的登记。
pub(crate) struct CollectionBase<'a> {
    load: Option<&'a dyn Fn() -> Value>,
    state: OnceCell<Value>,
    declared: Option<&'a DeclaredCollections>,
}

impl<'a> CollectionBase<'a> {
    pub(crate) fn empty() -> Self {
        Self {
            load: None,
            state: OnceCell::new(),
            declared: None,
        }
    }

    pub(crate) fn lazy(load: &'a dyn Fn() -> Value) -> Self {
        Self {
            load: Some(load),
            ..Self::empty()
        }
    }

    pub(crate) fn with_declared(mut self, declared: &'a DeclaredCollections) -> Self {
        self.declared = Some(declared);
        self
    }

    pub(super) fn state(&self) -> &Value {
        self.state
            .get_or_init(|| self.load.map_or(Value::Null, |load| load()))
    }
}

pub fn merge_schema(component_state: Value, field_store: &Value) -> Value {
    match field_store {
        Value::Null => component_state,
        store => overlay(Some(component_state), store),
    }
}

fn overlay(base: Option<Value>, store: &Value) -> Value {
    match store {
        Value::Object(fields) => overlay_fields(base, fields),
        Value::Array(items) => {
            let base = match base {
                Some(Value::Array(items)) => items,
                _ => Vec::new(),
            };
            Value::Array(items.iter().map(|item| resolve_item(&base, item)).collect())
        }
        scalar => scalar.clone(),
    }
}

fn overlay_fields(base: Option<Value>, fields: &Map<String, Value>) -> Value {
    let mut left = match base {
        Some(Value::Object(left)) => left,
        _ => Map::new(),
    };
    for (key, value) in fields {
        match left.get_mut(key) {
            Some(slot) => {
                let merged = overlay(Some(slot.take()), value);
                *slot = merged;
            }
            None => {
                left.insert(key.clone(), overlay(None, value));
            }
        }
    }
    Value::Object(left)
}

fn reference(item: &Value) -> Option<usize> {
    let offset = item.as_object()?.get(ITEM_REF)?.as_u64()?;
    usize::try_from(offset).ok()
}

fn resolve_item(base: &[Value], item: &Value) -> Value {
    let Some(offset) = reference(item) else {
        return overlay(None, item);
    };
    let base = base.get(offset).cloned();
    let fields = item.as_object().expect("referenced items are objects");
    if fields.len() == 1 {
        return base.unwrap_or(Value::Null);
    }
    let mut fields = fields.clone();
    fields.remove(ITEM_REF);
    overlay_fields(base, &fields)
}

/// 按 `merge_schema` 的规则取合并视图里某条路径上的数组，只解析这一条路径。
pub(crate) fn merged_array(base: &Value, store: &Value, path: &str) -> Option<Vec<Value>> {
    let mut base = Some(base);
    let mut store = Some(store);
    let mut element = None;
    for segment in path.split('.') {
        element = None;
        match store {
            None => base = base.and_then(|value| child(value, segment)),
            Some(Value::Object(fields)) => {
                base = base
                    .filter(|value| value.is_object())
                    .and_then(|value| child(value, segment));
                store = fields.get(segment);
            }
            Some(Value::Array(items)) => {
                let item = items.get(index(segment)?)?;
                let siblings = base.and_then(Value::as_array);
                element = Some(siblings.map_or(&[][..], Vec::as_slice));
                base = reference(item).and_then(|offset| siblings?.get(offset));
                store = Some(item);
            }
            Some(_) => return None,
        }
    }
    let merged = match (store, element) {
        (Some(item), Some(siblings)) => resolve_item(siblings, item),
        (Some(store), None) => overlay(base.cloned(), store),
        (None, _) => base?.clone(),
    };
    match merged {
        Value::Array(items) => Some(items),
        _ => None,
    }
}

fn child<'a>(value: &'a Value, segment: &str) -> Option<&'a Value> {
    match value {
        Value::Object(object) => object.get(segment),
        Value::Array(items) => items.get(index(segment)?),
        _ => None,
    }
}

/// 路径途中的每个数组下标都指向 store 里已有的元素。不成立时写入会在已有数组里补齐空元素，
/// 过期按钮因此能让已删除的条目以空对象复活。
pub(super) fn indices_exist(store: &Value, segments: &[&str]) -> bool {
    let mut current = Some(store);
    for segment in segments {
        current = match (index(segment), current) {
            (Some(offset), Some(Value::Array(items))) => match items.get(offset) {
                Some(item) => Some(item),
                None => return false,
            },
            (Some(_), _) => return false,
            (None, Some(Value::Object(object))) => object.get(*segment),
            (None, _) => None,
        };
    }
    true
}

/// 下标写入与集合操作只改 store 里的数组。store 还没有这份数组时先建立它：组件 state 里的条目
/// 以 `ITEM_REF` 下标引用，只有声明值按原值拷入，否则一次写入会用只含一条的新数组盖掉其余条目。
pub(super) fn materialize(
    store: &mut Value,
    event: &ComponentEvent,
    base: &CollectionBase<'_>,
    meter: &mut Meter<'_>,
) -> Result<(), FieldLimit> {
    let (path, collection) = match &event.operation {
        ComponentOperation::Update { .. } => match event.target.strip_prefix("field:") {
            Some(path) => (path, false),
            None => return Ok(()),
        },
        ComponentOperation::Call { params, .. } => match event.target.as_str() {
            FIELD_ADD | FIELD_REMOVE | FIELD_REORDER => {
                match params.first().and_then(Value::as_str) {
                    Some(name) if !name.is_empty() => (name, true),
                    _ => return Ok(()),
                }
            }
            _ => return Ok(()),
        },
    };
    let segments: Vec<&str> = path.split('.').collect();
    if !path_within_limits(&segments) {
        return Ok(());
    }
    for end in 1..=segments.len() {
        let wanted = match segments.get(end) {
            Some(next) => index(next).is_some(),
            None => collection,
        };
        if !wanted {
            continue;
        }
        let prefix = segments[..end].join(".");
        if get_path(store, &prefix).is_some() {
            continue;
        }
        if !indices_exist(store, &segments[..end]) {
            return Ok(());
        }
        let items = match merged_array(base.state(), store, &prefix) {
            Some(items) => (0..items.len())
                .map(|offset| json!({ ITEM_REF: offset }))
                .collect(),
            None => match base.declared.and_then(|declared| declared.get(&prefix)) {
                Some(items) => items.clone(),
                None => continue,
            },
        };
        write_path(store, &prefix, Value::Array(items), meter)?;
    }
    Ok(())
}
