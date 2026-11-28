//! 页面此刻展示的字段取值：field store 叠在组件 state 上，再补上按声明值渲染的集合。
//! 表单的提交面以它为准，用户没有动过的声明值集合因此同样进入提交面。

use super::budget::index;
use super::merge_schema;
use super::rendered::{RenderedCollection, RenderedCollections};
use serde_json::{Map, Value};

static NO_COLLECTIONS: RenderedCollections = RenderedCollections::new();

#[derive(Clone, Copy)]
pub struct FieldView<'a> {
    store: &'a Value,
    collections: &'a RenderedCollections,
}

impl<'a> FieldView<'a> {
    pub fn new(store: &'a Value, collections: &'a RenderedCollections) -> Self {
        Self { store, collections }
    }

    /// 没有渲染登记的视图，只叠 field store。
    pub fn from_store(store: &'a Value) -> Self {
        Self::new(store, &NO_COLLECTIONS)
    }

    pub fn field_store(&self) -> &'a Value {
        self.store
    }

    pub fn collections(&self) -> &'a RenderedCollections {
        self.collections
    }

    /// `scope` 为 Some 时只取 store 该顶层键下的字段，`state` 是这个作用域自己的取值。
    pub fn merge(&self, state: Value, scope: Option<&str>) -> Value {
        let store = match scope {
            Some(scope) => self.store.get(scope).unwrap_or(&Value::Null),
            None => self.store,
        };
        let mut view = merge_schema(state, store);
        for (path, collection) in self.collections {
            let RenderedCollection::Declared(items) = collection else {
                continue;
            };
            let path = match scope {
                Some(scope) => match path
                    .strip_prefix(scope)
                    .and_then(|rest| rest.strip_prefix('.'))
                {
                    Some(rest) => rest,
                    None => continue,
                },
                None => path.as_str(),
            };
            insert_declared(&mut view, path, items);
        }
        view
    }
}

/// 与渲染同一判定：路径上已经有数组时声明值不生效。途中缺的对象层补上，缺的数组元素不补。
fn insert_declared(view: &mut Value, path: &str, items: &[Value]) {
    let segments: Vec<&str> = path.split('.').collect();
    let Some((last, parents)) = segments.split_last() else {
        return;
    };
    if index(last).is_some() {
        return;
    }
    let mut current = view;
    for segment in parents {
        current = match index(segment) {
            Some(offset) => match current
                .as_array_mut()
                .and_then(|items| items.get_mut(offset))
            {
                Some(item) => item,
                None => return,
            },
            None => match object(current) {
                Some(fields) => fields
                    .entry(segment.to_string())
                    .or_insert_with(|| Value::Object(Map::new())),
                None => return,
            },
        };
    }
    if let Some(fields) = object(current) {
        if !matches!(fields.get(*last), Some(Value::Array(_))) {
            fields.insert(last.to_string(), Value::Array(items.to_vec()));
        }
    }
}

fn object(value: &mut Value) -> Option<&mut Map<String, Value>> {
    if value.is_null() {
        *value = Value::Object(Map::new());
    }
    value.as_object_mut()
}
