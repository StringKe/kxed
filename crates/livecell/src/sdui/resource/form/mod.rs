//! 表单页的服务端状态。`initial` 是装载时的取值，也是组件 state；客户端写入只存在 runtime 的 field store 里。
//! 提交面取 `FieldView::merge`：store 按渲染的同一规则叠在 `initial` 上，再补上按声明值展示的集合，因此提交的就是页面展示的取值。

mod change;
mod procedure;
mod render;

pub use change::{FieldChange, FormChangeCtx};
pub use render::render_form;

use self::change::FieldWatcher;
use crate::sdui::schema::{ClosureCtx, Dehydrator, Validator};
use crate::sdui::{ComponentEvent, ComponentOperation, EventCtx, RenderOperation};
use crate::store::{FieldView, get_path};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub struct FormState {
    scope: Option<String>,
    initial: Value,
    dirty: bool,
    touched: BTreeSet<String>,
    observed: BTreeMap<String, Value>,
    watchers: Vec<FieldWatcher>,
    #[cfg(feature = "fly")]
    async_options: Map<String, Value>,
}

impl FormState {
    pub fn new() -> Self {
        Self {
            scope: None,
            initial: Value::Object(Map::new()),
            dirty: false,
            touched: BTreeSet::new(),
            observed: BTreeMap::new(),
            watchers: Vec::new(),
            #[cfg(feature = "fly")]
            async_options: Map::new(),
        }
    }

    /// modal 使用独立的顶层 store 键，提交时只取该作用域的字段。
    pub fn scoped(scope: impl Into<String>) -> Self {
        Self {
            scope: Some(scope.into()),
            ..Self::new()
        }
    }

    pub fn scope(&self) -> Option<&str> {
        self.scope.as_deref()
    }

    pub fn initial(&self) -> &Value {
        &self.initial
    }

    /// 用一份取值重置表单。装载记录与重挂后重新取回记录都走这里；不触发变化回调。
    pub fn fill(&mut self, state: Value) {
        self.initial = state;
        self.dirty = false;
        self.touched.clear();
        self.observed.clear();
    }

    /// 认领一条字段更新，`fields` 取自 `EventCtx::fields`，是这条更新落地后的取值。
    /// 只接普通字段路径：`$table`、`$modal` 这类框架命名空间归各自组件管，混进表单提交面会把表格状态一起写进数据库。
    pub fn apply(&mut self, event: &ComponentEvent, fields: FieldView<'_>) -> bool {
        let Some((path, value)) = self.extract_update(event) else {
            return false;
        };
        self.touched.insert(path.to_owned());
        self.observed.insert(path.to_owned(), value.clone());
        self.dirty = self.differs(fields, &BTreeMap::new());
        true
    }

    pub(super) fn extract_update<'a>(
        &self,
        event: &'a ComponentEvent,
    ) -> Option<(&'a str, &'a Value)> {
        let ComponentOperation::Update { value } = &event.operation else {
            return None;
        };
        let path = event.target.strip_prefix("field:")?;
        let path = match &self.scope {
            Some(scope) => match path.strip_prefix(scope.as_str()) {
                Some(rest) if rest.starts_with('.') => &rest[1..],
                _ => return None,
            },
            None => path,
        };
        // `<name>:search`、`<name>:page` 这类控件状态与 `$` 开头的展示状态都不是字段取值。
        (!is_display_path(path) && !path.contains(':')).then_some((path, value))
    }

    /// 碰过的字段里有取值与装载时不同的；改回原值的字段不算。
    pub(super) fn differs(
        &self,
        fields: FieldView<'_>,
        pending_writes: &BTreeMap<String, Value>,
    ) -> bool {
        let shown = merged_current(&self.initial, self.scope.as_deref(), fields, pending_writes);
        let loaded = self.current(FieldView::new(&Value::Null, fields.collections()));
        self.touched
            .iter()
            .any(|path| !same(get_path(&shown, path), get_path(&loaded, path)))
    }

    /// 写入 `Select::options_async` 预加载结果；`fill()` 重置表单值时保留此缓存，且不进入提交面 `current()`。
    #[cfg(feature = "fly")]
    pub(crate) fn set_async_options(&mut self, options: Map<String, Value>) {
        self.async_options = options;
    }

    #[cfg(feature = "fly")]
    pub(crate) fn async_options(&self) -> &Map<String, Value> {
        &self.async_options
    }

    /// 组件 state。runtime 再把 field store 并到它上面渲染。
    pub fn state(&self) -> Value {
        #[cfg(feature = "fly")]
        if !self.async_options.is_empty() {
            if let Value::Object(mut map) = self.initial.clone() {
                map.insert(
                    crate::sdui::fields::select::async_options::ASYNC_OPTIONS_KEY.to_string(),
                    Value::Object(self.async_options.clone()),
                );
                return Value::Object(map);
            }
        }
        self.initial.clone()
    }

    /// 提交面的原始取值，未经 `Dehydrate` 管线，与页面展示的一致。`fields` 取自 `EventCtx::fields`。
    pub fn current(&self, fields: FieldView<'_>) -> Value {
        merged_current(
            &self.initial,
            self.scope.as_deref(),
            fields,
            &BTreeMap::new(),
        )
    }

    pub(super) fn evaluation_state(&self, fields: FieldView<'_>) -> Value {
        let mut state = self.current(fields);
        if let (Value::Object(dst), Value::Object(src)) = (&mut state, self.state()) {
            for (key, value) in src {
                if key.starts_with('$') {
                    dst.insert(key, value);
                }
            }
        }
        state
    }

    /// 本进程收到的字段更新让某个字段的取值不同于装载时。
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub(super) fn event_eval_ctx<'a>(
        empty: &'a BTreeMap<String, Vec<String>>,
        eval_state: &'a Value,
        ctx: &'a EventCtx<'_>,
    ) -> ClosureCtx<'a> {
        ClosureCtx::for_render(
            empty,
            eval_state,
            ctx.viewer(),
            RenderOperation::Event,
            false,
        )
        .with_language(ctx.locale(), ctx.catalog())
    }

    /// 校验并产出提交面。校验失败时错误已经写进事件上下文，返回 `None`；失败文案按事件上下文的 page locale 与应用目录取，与 render 同一查找顺序。
    pub fn submit(
        &self,
        validator: &Validator,
        dehydrator: &Dehydrator,
        ctx: &mut EventCtx<'_>,
    ) -> Option<Value> {
        self.submit_for_record(validator, dehydrator, None, ctx)
    }

    /// 动作弹窗的提交：`record` 是服务端保存的所属记录，字段闭包读到的 `ClosureCtx::record` 与渲染时相同。
    pub(crate) fn submit_for_record(
        &self,
        validator: &Validator,
        dehydrator: &Dehydrator,
        record: Option<&Value>,
        ctx: &mut EventCtx<'_>,
    ) -> Option<Value> {
        let state = self.current(ctx.fields());
        let eval_state = self.evaluation_state(ctx.fields());
        let empty = BTreeMap::new();
        let errors = validator.run_in(&owned_by(
            Self::event_eval_ctx(&empty, &eval_state, ctx),
            record,
        ));
        let valid = errors.is_empty();
        for (field, messages) in errors {
            let path = self
                .scope
                .as_ref()
                .map_or_else(|| field.clone(), |scope| format!("{scope}.{field}"));
            for message in messages {
                ctx.add_error(path.clone(), message);
            }
        }
        if !valid {
            return None;
        }
        let eval_ctx = owned_by(Self::event_eval_ctx(&empty, &eval_state, ctx), record);
        Some(dehydrator.apply_in(&state, &eval_ctx))
    }
}

fn owned_by<'a>(ctx: ClosureCtx<'a>, record: Option<&'a Value>) -> ClosureCtx<'a> {
    match record {
        Some(record) => ctx.with_record(record),
        None => ctx,
    }
}

/// 合并表单当前视图并叠加本条事件回调中暂存的 `write_field` 写入，使 `get`/`current`/`is_dirty` 在离开 `event` 前即保持一致。
pub(super) fn merged_current(
    initial: &Value,
    scope: Option<&str>,
    fields: FieldView<'_>,
    pending_writes: &BTreeMap<String, Value>,
) -> Value {
    let mut current = fields.merge(initial.clone(), scope);
    if scope.is_none() {
        match &mut current {
            Value::Object(map) => map.retain(|name, _| !name.starts_with('$')),
            other => *other = Value::Object(Map::new()),
        }
    }
    let store = match scope {
        Some(scope) => fields.field_store().get(scope).unwrap_or(&Value::Null),
        None => fields.field_store(),
    };
    strip_display(&mut current, store, Some(initial));
    for (path, value) in pending_writes {
        overlay_path(&mut current, path, value.clone());
    }
    current
}

/// 任一段以 `$` 开头的路径是框架命名空间或只读展示状态，不是表单取值。
pub(super) fn is_display_path(path: &str) -> bool {
    path.split('.').any(|segment| segment.starts_with('$'))
}

/// 去掉 field store 里写进条目或对象内部的 `$` 展示状态；装载值里本来就有的同名键（如 JSON 列）原样保留。
fn strip_display(view: &mut Value, store: &Value, initial: Option<&Value>) {
    match (view, store) {
        (Value::Object(view), Value::Object(store)) => {
            for (key, nested) in store {
                let loaded = initial.and_then(|value| value.get(key));
                if key.starts_with('$') && loaded.is_none() {
                    view.remove(key);
                } else if let Some(shown) = view.get_mut(key) {
                    strip_display(shown, nested, loaded);
                }
            }
        }
        (Value::Array(view), Value::Array(store)) => {
            for (offset, (shown, nested)) in view.iter_mut().zip(store).enumerate() {
                strip_display(shown, nested, initial.and_then(|value| value.get(offset)));
            }
        }
        _ => {}
    }
}

fn overlay_path(root: &mut Value, path: &str, value: Value) {
    let segments: Vec<&str> = path.split('.').collect();
    let mut cursor = root;
    for (idx, segment) in segments.iter().enumerate() {
        let is_last = idx + 1 == segments.len();
        if let Ok(offset) = segment.parse::<usize>() {
            if !cursor.is_array() {
                *cursor = Value::Array(Vec::new());
            }
            let items = cursor.as_array_mut().expect("array initialized");
            if offset >= items.len() {
                return;
            }
            if is_last {
                items[offset] = value;
                return;
            }
            cursor = &mut items[offset];
            continue;
        }
        if !cursor.is_object() {
            *cursor = Value::Object(Map::new());
        }
        let map = cursor.as_object_mut().expect("object initialized");
        if is_last {
            map.insert((*segment).to_owned(), value);
            return;
        }
        let next_is_index = segments[idx + 1].parse::<usize>().is_ok();
        cursor = map.entry((*segment).to_owned()).or_insert_with(|| {
            if next_is_index {
                Value::Array(Vec::new())
            } else {
                Value::Object(Map::new())
            }
        });
    }
}

/// 提交意义上的相同：缺席、null、空串与空数组都是空值，清空一个原本没有值的字段不算改动；`<name>:search` 这类控件状态键不参与比较。
/// 集合操作会给没有 `id` 的条目补上 id，页面改不了 id，只有一侧有的 `id` 不算改动。
fn same(left: Option<&Value>, right: Option<&Value>) -> bool {
    let blank = |value: &&Value| match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        _ => false,
    };
    match (left.filter(|v| !blank(v)), right.filter(|v| !blank(v))) {
        (None, None) => true,
        (Some(Value::Object(left)), Some(Value::Object(right))) => left
            .keys()
            .chain(right.keys())
            .filter(|key| !key.contains(':'))
            .filter(|key| *key != "id" || (left.contains_key("id") && right.contains_key("id")))
            .all(|key| same(left.get(key), right.get(key))),
        (Some(Value::Array(left)), Some(Value::Array(right))) => {
            left.len() == right.len() && left.iter().zip(right).all(|(l, r)| same(Some(l), Some(r)))
        }
        (left, right) => left == right,
    }
}

impl Default for FormState {
    fn default() -> Self {
        Self::new()
    }
}
