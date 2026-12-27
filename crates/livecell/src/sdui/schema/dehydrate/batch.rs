//! 从 field store 生成提交面。`from_schema` 构造的转换器从空对象开始，只写入留在提交面上的字段；只用 `field` 构造时逐字段就地改写，table state 这类非字段条目原样保留。两种模式下被排除的字段都整条路径消失。容器字段按自身取值写入，再逐条应用子字段声明。

use crate::sdui::schema::derived::{FieldSet, covers, merge_defaults, resolve_defaults};
use crate::sdui::schema::field::AsField;
use crate::sdui::schema::{ClosureCtx, Field, IntoSchema};
use crate::sdui::{RenderOperation, Viewer};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// 按声明顺序持有一组字段的提交面转换器。
#[derive(Clone, Default)]
pub struct Dehydrator {
    fields: FieldSet,
}

impl Dehydrator {
    pub fn new() -> Self {
        Self::default()
    }

    /// 只输出 schema 渲染时出现的字段：disabled、readonly、不可见字段与表单外的键都不进提交面。
    pub fn from_schema(schema: impl IntoSchema) -> Self {
        Self::new().schema(schema)
    }

    /// 再追加一份派生来源，同名字段以先出现的为准。
    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.fields.source(schema.into_schema());
        self
    }

    /// 追加字段；与派生字段同名时替换派生的声明。
    pub fn field(mut self, field: &impl AsField) -> Self {
        self.fields.push(field.as_field().clone());
        self
    }

    pub fn fields<'a, F>(mut self, fields: impl IntoIterator<Item = &'a F>) -> Self
    where
        F: AsField + 'a,
    {
        for field in fields {
            self.fields.push(field.as_field().clone());
        }
        self
    }

    /// 派生时去掉名为 `name` 的字段及其子字段。
    pub fn without(mut self, name: impl Into<String>) -> Self {
        self.fields.exclude(name.into());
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

    #[cfg(feature = "fly")]
    pub(crate) fn cursor_updates_affect_form(
        &self,
        record: &Value,
        viewer: &Viewer,
        updates: &[(&str, &Value)],
    ) -> bool {
        if !self.fields.derives() {
            return true;
        }
        let mut restored = record.clone();
        for (path, value) in updates {
            set_path(&mut restored, path, (*value).clone());
        }
        let errors = BTreeMap::new();
        let before = ClosureCtx::for_render(&errors, record, viewer, RenderOperation::Event, false);
        let after =
            ClosureCtx::for_render(&errors, &restored, viewer, RenderOperation::Event, false);
        // 同名字段或自定义转换可能读取向导状态，此时这份快照仍然能改变提交值。
        [&before, &after].into_iter().any(|ctx| {
            self.fields.entries(ctx).iter().any(|entry| {
                updates
                    .iter()
                    .any(|(path, _)| covers(path, &entry.name) || covers(&entry.name, path))
            })
        }) || self.apply_in(record, &before) != self.apply_in(&restored, &after)
    }

    /// 在既有渲染上下文里转换，供组件复用同一份 state 求值。
    pub fn apply_in(&self, store: &Value, ctx: &ClosureCtx<'_>) -> Value {
        let mut output = if self.fields.derives() {
            Value::Object(Map::new())
        } else {
            store.clone()
        };
        let (merged_ctx_state, entries) =
            resolve_defaults(ctx.schema_state(), ctx, |c| self.fields.entries(c));
        let effective_ctx = merged_ctx_state
            .as_ref()
            .map(|state| ctx.with_schema_state(state))
            .unwrap_or(*ctx);
        let merged_store = merge_defaults(Some(store), ctx, &entries);
        let effective_store = merged_store.as_ref().unwrap_or(store);
        let mut removed: Vec<String> = Vec::new();
        for entry in entries {
            if removed.iter().any(|prefix| covers(prefix, &entry.name)) {
                continue;
            }
            let scoped = effective_ctx.for_scope(&entry.scope);
            if !apply_one(effective_store, &mut output, &entry.field, &scoped) {
                removed.push(entry.name);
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
        Some(Value::Array(items)) if field.nested.is_some() => {
            let skeleton = field
                .container_kind
                .map(|kind| kind.skeleton_items(&items))
                .unwrap_or_default();
            set_path(output, &name, Value::Array(skeleton));
            true
        }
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

pub(crate) fn get_path<'a>(store: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.')
        .try_fold(store, |value, segment| match value {
            Value::Object(entries) => entries.get(segment),
            Value::Array(items) => items.get(segment.parse::<usize>().ok()?),
            _ => None,
        })
}

/// 只在既有结构里写：对象缺 key 会补齐，数组下标越界直接放弃。名字来自服务端字段声明而不是浏览器，因此不需要 store 那套增长上限，但也不替它扩容。
pub(crate) fn set_path(store: &mut Value, path: &str, value: Value) {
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
            if let Ok(index) = segment.parse::<usize>()
                && index < items.len()
            {
                items[index] = value;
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
pub(crate) fn remove_path(store: &mut Value, path: &str) {
    let Some((head, rest)) = path.split_once('.') else {
        match store {
            Value::Object(entries) => {
                entries.remove(path);
            }
            Value::Array(items) => {
                if let Ok(index) = path.parse::<usize>()
                    && index < items.len()
                {
                    items[index] = Value::Null;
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
