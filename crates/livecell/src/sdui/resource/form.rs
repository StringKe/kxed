//! 表单页的服务端状态。`initial` 是装载时的取值，也是组件 state；客户端写入只存在 runtime 的 field store 里。
//! 提交面取 `FieldView::merge`：store 按渲染的同一规则叠在 `initial` 上，再补上按声明值展示的集合，因此提交的就是页面展示的取值。

use crate::hooks::{FormHook, HookPayload, HookResourcePageKind};
use crate::sdui::actions::{Button, Link};
use crate::sdui::fields::remote_options;
use crate::sdui::schema::derived::{covers, FieldSet};
use crate::sdui::schema::{
    ClosureCtx, Dehydrator, ElementKind, IntoSchema, OptionsTrigger, Schema, Validator,
};
use crate::sdui::{
    view, ComponentEvent, ComponentOperation, EventCtx, FieldErrors, Lazy, LiveError, LiveResult,
    RenderCtx, RenderOperation, RenderSink, RenderSsr, SchemaRender,
};
use crate::store::FieldView;
use serde_json::{Map, Value};
use std::collections::BTreeSet;

pub struct FormState {
    scope: Option<String>,
    initial: Value,
    dirty: bool,
    touched: BTreeSet<String>,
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

    /// 用一份取值重置表单。装载记录与重挂后重新取回记录都走这里。
    pub fn fill(&mut self, state: Value) {
        self.initial = state;
        self.dirty = false;
        self.touched.clear();
    }

    /// 认领一条字段更新。只接普通字段路径：`$table`、`$modal` 这类框架命名空间归各自组件管，混进表单提交面会把表格状态一起写进数据库。
    pub fn apply(&mut self, event: &ComponentEvent) -> bool {
        let Some(path) = event.target.strip_prefix("field:") else {
            return false;
        };
        let path = match &self.scope {
            Some(scope) => match path.strip_prefix(scope.as_str()) {
                Some(rest) if rest.starts_with('.') => &rest[1..],
                _ => return false,
            },
            None => path,
        };
        // `<name>:search`、`<name>:page` 这类控件状态不是字段取值。
        let claimed = matches!(event.operation, ComponentOperation::Update { .. })
            && !path.starts_with('$')
            && !path.contains(':');
        self.dirty |= claimed;
        if claimed {
            self.touched.insert(path.to_owned());
        }
        claimed
    }

    /// 写入 `Select::options_async` 预加载结果；`fill()` 重置表单值时保留此缓存，且不进入提交面 `current()`。
    #[cfg(feature = "fly")]
    pub(crate) fn set_async_options(&mut self, options: Map<String, Value>) {
        self.async_options = options;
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
        let view = fields.merge(self.initial.clone(), self.scope.as_deref());
        if self.scope.is_some() {
            return view;
        }
        Value::Object(
            view.as_object()
                .into_iter()
                .flatten()
                .filter(|(name, _)| !name.starts_with('$'))
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
        )
    }

    /// 本进程收到过字段更新。
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// 校验并产出提交面。校验失败时错误已经写进事件上下文，返回 `None`；失败文案按事件上下文的 page locale 与应用目录取，与 render 同一查找顺序。
    pub fn submit(
        &self,
        validator: &Validator,
        dehydrator: &Dehydrator,
        ctx: &mut EventCtx<'_>,
    ) -> Option<Value> {
        let state = self.current(ctx.fields());
        let errors = validator.run_localized(&state, ctx.viewer(), RenderOperation::Event, &ctx);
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
        Some(dehydrator.apply_as(&state, ctx.viewer(), RenderOperation::Event))
    }

    /// 绑定 procedure 的表单提交：脱水后调用 `Schema::bind` 的 procedure。校验失败时字段错误已写进事件上下文，返回 `Ok(None)`。
    pub async fn call(&self, schema: &Schema, ctx: &mut EventCtx<'_>) -> LiveResult<Option<Value>> {
        let name = bound(schema)?;
        let state = self.current(ctx.fields());
        let input = Dehydrator::from_schema(schema.clone()).apply_as(
            &state,
            ctx.viewer(),
            RenderOperation::Event,
        );
        let outcome = ctx.procedures()?.call(name, input).await;
        match outcome {
            Ok(output) => Ok(Some(output)),
            Err(error) if !error.fields().is_empty() => {
                self.write_errors(error.fields(), |_| true, ctx);
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// 失焦或输入后的即时校验：只校验不执行，错误只写本表单收到过更新的字段，未碰过的字段不提前报错。
    pub async fn validate(&self, schema: &Schema, ctx: &mut EventCtx<'_>) -> LiveResult {
        let name = bound(schema)?;
        let state = self.current(ctx.fields());
        let input = Dehydrator::from_schema(schema.clone()).apply_as(
            &state,
            ctx.viewer(),
            RenderOperation::Event,
        );
        let outcome = ctx.procedures()?.validate(name, input).await;
        match outcome {
            Err(error) if !error.fields().is_empty() => {
                let touched = |field: &str| {
                    self.touched
                        .iter()
                        .any(|path| covers(path, field) || covers(field, path))
                };
                self.write_errors(error.fields(), touched, ctx);
                Ok(())
            }
            other => other,
        }
    }

    /// `Select::remote` 的搜索与「加载更多」：事件属于 `schema` 里某个远程选项字段时取一页选项写进 state，返回 `true`；搜索替换已取回的选项，翻页追加在后面。
    pub async fn options(
        &mut self,
        schema: &Schema,
        event: &ComponentEvent,
        ctx: &EventCtx<'_>,
    ) -> LiveResult<bool> {
        let ComponentOperation::Update { value } = &event.operation else {
            return Ok(false);
        };
        let Some(path) = event.target.strip_prefix("field:") else {
            return Ok(false);
        };
        let (name, control) = path.rsplit_once(':').unwrap_or((path, ""));
        let (name, control) = match control {
            "search" | "page" | "mention" => (name, control),
            _ => (path, ""),
        };
        let Some((procedure, trigger)) = remote_procedure(schema, name) else {
            return Ok(false);
        };
        let state = self.current(ctx.fields());
        let read = |key: String| state.get(&key).cloned().unwrap_or(Value::Null);
        let text = value.as_str().unwrap_or_default();
        let (search, page) = match (trigger, control) {
            (OptionsTrigger::Search, "search") => (text.to_owned(), 1),
            (OptionsTrigger::Search, "page") => (
                read(format!("{name}:search"))
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                value.as_u64().unwrap_or(0).saturating_add(1),
            ),
            (OptionsTrigger::Text, "") => (text.to_owned(), 1),
            (OptionsTrigger::Mention, "mention") => (text.chars().skip(1).collect::<String>(), 1),
            _ => return Ok(false),
        };
        let (mut options, more) = remote_options::fetch(
            ctx.procedures()?,
            procedure,
            &search,
            page,
            read(name.to_owned()),
        )
        .await?;
        let initial = self
            .initial
            .as_object_mut()
            .ok_or_else(|| LiveError::internal("form state is not an object"))?;
        if page > 1 {
            if let Some(Value::Array(loaded)) = initial.remove(&remote_options::options_key(name)) {
                options.splice(0..0, loaded);
            }
        }
        initial.insert(remote_options::options_key(name), Value::Array(options));
        initial.insert(remote_options::more_key(name), more.into());
        Ok(true)
    }

    fn write_errors(
        &self,
        fields: &FieldErrors,
        keep: impl Fn(&str) -> bool,
        ctx: &mut EventCtx<'_>,
    ) {
        for (field, messages) in fields.iter().filter(|(field, _)| keep(field)) {
            let path = self
                .scope
                .as_ref()
                .map_or_else(|| field.clone(), |scope| format!("{scope}.{field}"));
            for message in messages {
                ctx.add_error(path.clone(), message.clone());
            }
        }
    }
}

fn remote_procedure(schema: &Schema, name: &str) -> Option<(&'static str, OptionsTrigger)> {
    let mut fields = FieldSet::default();
    fields.source(schema.clone().into_schema());
    fields
        .entries(&ClosureCtx::empty())
        .into_iter()
        .find(|entry| entry.name == name)
        .and_then(|entry| Some((entry.field.options_procedure?, entry.field.options_trigger)))
}

fn bound(schema: &Schema) -> LiveResult<&'static str> {
    schema.procedure().ok_or_else(|| {
        LiveError::internal("the form schema is not bound to a procedure; use Schema::bind")
    })
}

impl Default for FormState {
    fn default() -> Self {
        Self::new()
    }
}

/// 动作由应用层提供，使通用表单不依赖 Resource 的事件名称与保存流程。
pub fn render_form(
    ctx: &RenderCtx<'_>,
    schema: Schema,
    submit: Button,
    cancel: Option<Link>,
    sink: &mut RenderSink<'_>,
) {
    let mut actions =
        Schema::new().component(submit.extra_attribute("data-livecell-validate", "true"));
    // 与 Fly 新建、编辑页的提交区同形：取消是默认按钮，不是文字链接。
    if let Some(cancel) = cancel {
        actions = actions.component(cancel.button());
    }
    render_form_shell(ctx, schema, actions, "form", false, sink);
}

fn render_form_shell(
    ctx: &RenderCtx<'_>,
    fields: Schema,
    actions: Schema,
    fallback_op: &'static str,
    is_dirty: bool,
    sink: &mut RenderSink<'_>,
) {
    let kind = ctx
        .hook_runtime()
        .and_then(|r| r.ambient().resource_page_kind);
    let operation = match kind {
        Some(HookResourcePageKind::Create) => "create",
        Some(HookResourcePageKind::Edit) => "edit",
        Some(HookResourcePageKind::View) => "view",
        Some(HookResourcePageKind::List) => "list",
        None => fallback_op,
    };
    let payload = HookPayload::Form {
        operation,
        is_dirty,
    };
    let form_class = ElementKind::RESOURCE_FORM.default_classes();
    let actions_class = ElementKind::RESOURCE_FORM_ACTIONS.default_classes();
    let fields_ref = &fields;
    let actions_ref = &actions;
    view! {
        <div class={form_class} data-livecell-validate-scope="true">
            {Lazy::new(|s| {
                ctx.render_hook_to(FormHook::FieldsBefore, payload, s);
                ctx.render_ref(fields_ref, s);
                ctx.render_hook_to(FormHook::FieldsAfter, payload, s);
                ctx.render_hook_to(FormHook::ActionsBefore, payload, s);
            })}
            <div class={actions_class}>
                {Lazy::new(|s| {
                    ctx.render_hook_to(FormHook::ActionsStart, payload, s);
                    ctx.render_ref(actions_ref, s);
                    ctx.render_hook_to(FormHook::ActionsEnd, payload, s);
                })}
            </div>
            {Lazy::new(|s| {
                ctx.render_hook_to(FormHook::ActionsAfter, payload, s);
            })}
        </div>
    }
    .render_to(sink);
}
