//! field store 与组件 schema state 的合并视图，以及集合写入前在 store 里建立数组。
//! 对象逐层合并、数组与标量整值覆盖：store 只记客户端写过的路径，顶层覆盖会让
//! `profile.name` 的一次编辑抹掉 `profile` 下的其余字段。

use super::budget::{index, FieldLimit, Meter};
use super::reference::{self, ITEM_REF};
use super::rendered::{shape, RenderedCollection, RenderedCollections};
use super::{get_path, path_within_limits, write_path, FIELD_ADD, FIELD_REMOVE, FIELD_REORDER};
use crate::{ComponentEvent, ComponentOperation};
use serde_json::{Map, Value};
use std::cell::OnceCell;

/// 集合写入的来源：组件 state 按需读取一次，渲染登记取自最近一次渲染。
pub(crate) struct CollectionBase<'a> {
    load: Option<&'a dyn Fn() -> Value>,
    state: OnceCell<Value>,
    collections: Option<&'a RenderedCollections>,
}

impl<'a> CollectionBase<'a> {
    pub(crate) fn empty() -> Self {
        Self {
            load: None,
            state: OnceCell::new(),
            collections: None,
        }
    }

    pub(crate) fn lazy(load: &'a dyn Fn() -> Value) -> Self {
        Self {
            load: Some(load),
            ..Self::empty()
        }
    }

    pub(crate) fn with_collections(mut self, collections: &'a RenderedCollections) -> Self {
        self.collections = Some(collections);
        self
    }

    pub(super) fn state(&self) -> &Value {
        self.state
            .get_or_init(|| self.load.map_or(Value::Null, |load| load()))
    }

    fn collection(&self, path: &str) -> Option<&RenderedCollection> {
        self.collections?.get(path)
    }

    /// 客户端写入的引用只能落在页面按合并视图渲染过的集合上，嵌套集合按路径形状比对。
    pub(super) fn allows_references(&self, path: &str) -> bool {
        let wanted = shape(path);
        self.collections.is_some_and(|collections| {
            collections.iter().any(|(registered, collection)| {
                *collection == RenderedCollection::View && shape(registered) == wanted
            })
        })
    }
}

pub fn merge_schema(component_state: Value, field_store: &Value) -> Value {
    match field_store {
        Value::Null => component_state,
        store => overlay(Some(component_state), store).unwrap_or(Value::Null),
    }
}

/// store 数组里的引用绑不上时整份数组让位给组件 state，结果即 `base` 原样。
fn overlay(base: Option<Value>, store: &Value) -> Option<Value> {
    match store {
        Value::Object(fields) => Some(overlay_fields(base, fields)),
        Value::Array(items) => {
            let siblings = match &base {
                Some(Value::Array(siblings)) => siblings.as_slice(),
                _ => &[],
            };
            match overlay_items(siblings, items) {
                Some(items) => Some(Value::Array(items)),
                None => base,
            }
        }
        scalar => Some(scalar.clone()),
    }
}

fn overlay_items(base: &[Value], items: &[Value]) -> Option<Vec<Value>> {
    let bound = reference::bind(base, items)?;
    items
        .iter()
        .zip(bound)
        .map(|(item, target)| match (target, item) {
            (Some(target), Value::Object(fields)) => {
                Some(overlay_fields(Some(target.clone()), fields))
            }
            (_, item) => overlay(None, item),
        })
        .collect()
}

fn overlay_fields(base: Option<Value>, fields: &Map<String, Value>) -> Value {
    let mut left = match base {
        Some(Value::Object(left)) => left,
        _ => Map::new(),
    };
    for (key, value) in fields {
        if key == ITEM_REF {
            continue;
        }
        match left.get_mut(key) {
            Some(slot) => {
                if let Some(merged) = overlay(Some(slot.take()), value) {
                    *slot = merged;
                }
            }
            None => {
                if let Some(merged) = overlay(None, value) {
                    left.insert(key.clone(), merged);
                }
            }
        }
    }
    Value::Object(left)
}

/// 按 `merge_schema` 的规则取合并视图里某条路径上的数组，只解析这一条路径。
pub(crate) fn merged_array(base: &Value, store: &Value, path: &str) -> Option<Vec<Value>> {
    let mut base = Some(base);
    let mut store = Some(store);
    for segment in path.split('.') {
        match store {
            None => base = base.and_then(|value| child(value, segment)),
            Some(Value::Object(fields)) => {
                base = base
                    .filter(|value| value.is_object())
                    .and_then(|value| child(value, segment));
                store = fields.get(segment);
            }
            Some(Value::Array(items)) => {
                let offset = index(segment)?;
                let siblings = base
                    .and_then(Value::as_array)
                    .map_or(&[][..], Vec::as_slice);
                match reference::bind(siblings, items) {
                    Some(bound) => {
                        base = bound.get(offset).copied().flatten();
                        store = Some(items.get(offset)?);
                    }
                    None => {
                        base = siblings.get(offset);
                        store = None;
                    }
                }
            }
            Some(_) => return None,
        }
    }
    let merged = match store {
        Some(store) => overlay(base.cloned(), store)?,
        None => base?.clone(),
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

/// 写入位置上的组件 state：沿 store 已有的引用走，store 缺席时只穿过对象键。
/// 穿过 store 里没有的数组下标时写入会新建条目，那里没有组件 state 可绑。
pub(super) fn base_at<'a>(state: &'a Value, store: &Value, segments: &[&str]) -> Option<&'a Value> {
    let mut base = Some(state);
    let mut store = Some(store);
    for segment in segments {
        match store {
            Some(Value::Array(items)) => {
                let siblings = base
                    .and_then(Value::as_array)
                    .map_or(&[][..], Vec::as_slice);
                let bound = reference::bind(siblings, items)?;
                base = *bound.get(index(segment)?)?;
                store = items.get(index(segment)?);
            }
            Some(Value::Object(fields)) => {
                base = base.and_then(|value| value.as_object()?.get(*segment));
                store = fields.get(*segment);
            }
            Some(_) => return None,
            None if index(segment).is_some() => return None,
            None => base = base.and_then(|value| value.as_object()?.get(*segment)),
        }
    }
    base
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

/// store 缺目标数组时按渲染登记先建立：按视图渲染的写成引用，按声明值渲染的拷入声明值。
/// 组件 state 有数组却没有视图登记时返回 false：建数组要么泄漏未渲染的条目，
/// 要么用只含一条的新数组盖掉其余条目，写入整条丢弃。
pub(super) fn materialize(
    store: &mut Value,
    event: &ComponentEvent,
    base: &CollectionBase<'_>,
    meter: &mut Meter<'_>,
) -> Result<bool, FieldLimit> {
    let (path, collection) = match &event.operation {
        ComponentOperation::Update { .. } => match event.target.strip_prefix("field:") {
            Some(path) => (path, false),
            None => return Ok(true),
        },
        ComponentOperation::Call { params, .. } => match event.target.as_str() {
            FIELD_ADD | FIELD_REMOVE | FIELD_REORDER => {
                match params.first().and_then(Value::as_str) {
                    Some(name) if !name.is_empty() => (name, true),
                    _ => return Ok(true),
                }
            }
            _ => return Ok(true),
        },
    };
    let segments: Vec<&str> = path.split('.').collect();
    if !path_within_limits(&segments) {
        return Ok(true);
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
            return Ok(true);
        }
        let state = base_at(base.state(), store, &segments[..end]).and_then(Value::as_array);
        let items = match (base.collection(&prefix), state) {
            (Some(RenderedCollection::View), Some(state)) => reference::references(state),
            (Some(RenderedCollection::Declared(items)), None) => items.clone(),
            (_, Some(_)) => return Ok(false),
            (_, None) => continue,
        };
        write_path(store, &prefix, Value::Array(items), meter)?;
    }
    Ok(true)
}
