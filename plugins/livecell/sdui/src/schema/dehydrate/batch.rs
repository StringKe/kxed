//! 从 field store 生成提交面。逐字段改写而不是重建，因此 table state 这类非字段条目原样保留，
//! 被排除的字段则整条路径消失。

use crate::schema::field::AsField;
use crate::schema::nested::expand;
use crate::schema::{ClosureCtx, Field};
use crate::{RenderOperation, Viewer};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// 按声明顺序持有一组字段的提交面转换器。
#[derive(Clone, Default)]
pub struct Dehydrator {
    fields: Vec<Field>,
}

impl Dehydrator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn field(mut self, field: &impl AsField) -> Self {
        self.fields.push(field.as_field().clone());
        self
    }

    pub fn fields<'a, F>(mut self, fields: impl IntoIterator<Item = &'a F>) -> Self
    where
        F: AsField + 'a,
    {
        self.fields
            .extend(fields.into_iter().map(|field| field.as_field().clone()));
        self
    }

    /// 以匿名访问者转换。闭包要读 `ctx.viewer()` 时用 `apply_as`。
    pub fn apply(&self, store: &Value) -> Value {
        self.apply_as(store, &Viewer::anonymous(), RenderOperation::Event)
    }

    pub fn apply_as(&self, store: &Value, viewer: &Viewer, operation: RenderOperation) -> Value {
        let empty = BTreeMap::new();
        let ctx = ClosureCtx::for_render(&empty, store, viewer, operation, false);
        self.apply_in(store, &ctx)
    }

    /// 在既有渲染上下文里转换，供组件复用同一份 state 求值。
    pub fn apply_in(&self, store: &Value, ctx: &ClosureCtx<'_>) -> Value {
        let mut output = store.clone();
        for field in &self.fields {
            if !apply_one(store, &mut output, field, ctx) {
                continue;
            }
            let mut removed: Vec<String> = Vec::new();
            for nested in expand(field, ctx) {
                let under_removed = removed.iter().any(|prefix| {
                    nested.name == *prefix || nested.name.starts_with(&format!("{prefix}."))
                });
                if under_removed {
                    continue;
                }
                if !apply_one(
                    store,
                    &mut output,
                    &nested.field,
                    &ctx.for_scope(&nested.scope),
                ) {
                    removed.push(nested.name);
                }
            }
        }
        output
    }
}

/// 返回字段是否留在提交面上；被排除的容器连同子字段整条路径一起消失。
fn apply_one(store: &Value, output: &mut Value, field: &Field, ctx: &ClosureCtx<'_>) -> bool {
    let name = field.prepare(ctx).name;
    let raw = get_path(store, &name).cloned();
    match field.dehydrated(raw.as_ref(), ctx) {
        Some(Value::Null) if raw.is_none() => true,
        Some(value) => {
            set_path(output, &name, value);
            true
        }
        None => {
            remove_path(output, &name);
            false
        }
    }
}

fn get_path<'a>(store: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.')
        .try_fold(store, |value, segment| match value {
            Value::Object(entries) => entries.get(segment),
            Value::Array(items) => items.get(segment.parse::<usize>().ok()?),
            _ => None,
        })
}

/// 只在既有结构里写：对象缺 key 会补齐，数组下标越界直接放弃。
/// 名字来自服务端字段声明而不是浏览器，因此不需要 store 那套增长上限，但也不替它扩容。
fn set_path(store: &mut Value, path: &str, value: Value) {
    let Some((head, rest)) = path.split_once('.') else {
        assign(store, path, value);
        return;
    };
    let numeric = rest
        .split('.')
        .next()
        .is_some_and(|segment| segment.parse::<usize>().is_ok());
    let Some(child) = descend(store, head, numeric) else {
        return;
    };
    set_path(child, rest, value);
}

fn assign(store: &mut Value, segment: &str, value: Value) {
    match store {
        Value::Object(entries) => {
            entries.insert(segment.to_string(), value);
        }
        Value::Array(items) => {
            if let Ok(index) = segment.parse::<usize>() {
                if index < items.len() {
                    items[index] = value;
                }
            }
        }
        _ => {}
    }
}

fn descend<'a>(store: &'a mut Value, segment: &str, numeric: bool) -> Option<&'a mut Value> {
    if let Ok(index) = segment.parse::<usize>() {
        return store.as_array_mut().and_then(|items| items.get_mut(index));
    }
    let entries = match store {
        Value::Object(entries) => entries,
        _ => return None,
    };
    Some(entries.entry(segment.to_string()).or_insert_with(|| {
        if numeric {
            Value::Array(Vec::new())
        } else {
            Value::Object(Map::new())
        }
    }))
}

/// 数组元素置 Null 而不是 remove：整体前移会让后续下标与浏览器 DOM 的 index 语义脱节。
fn remove_path(store: &mut Value, path: &str) {
    let Some((head, rest)) = path.split_once('.') else {
        match store {
            Value::Object(entries) => {
                entries.remove(path);
            }
            Value::Array(items) => {
                if let Ok(index) = path.parse::<usize>() {
                    if index < items.len() {
                        items[index] = Value::Null;
                    }
                }
            }
            _ => {}
        }
        return;
    };
    if let Some(child) = child_mut(store, head) {
        remove_path(child, rest);
    }
}

fn child_mut<'a>(store: &'a mut Value, segment: &str) -> Option<&'a mut Value> {
    match store {
        Value::Object(entries) => entries.get_mut(segment),
        Value::Array(items) => items.get_mut(segment.parse::<usize>().ok()?),
        _ => None,
    }
}
