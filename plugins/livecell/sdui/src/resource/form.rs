//! 表单页的服务端状态。`initial` 是装载时的取值，也是组件 state；客户端写入只存在 runtime 的
//! field store 里。提交面取 `FieldView::merge`：store 按渲染的同一规则叠在 `initial` 上，
//! 再补上按声明值展示的集合，因此提交的就是页面展示的取值。

use crate::actions::{Button, Link};
use crate::schema::{Dehydrator, ElementKind, Schema, Validator};
use crate::{
    ComponentEvent, ComponentOperation, EventCtx, Html, HtmlDiv, Locale, RenderCtx,
    RenderOperation, SchemaRender, ToHtml,
};
use kxed_livecell::store::FieldView;
use serde_json::{Map, Value};

pub struct FormState {
    scope: Option<String>,
    initial: Value,
    dirty: bool,
}

impl FormState {
    pub fn new() -> Self {
        Self {
            scope: None,
            initial: object(),
            dirty: false,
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
    }

    /// 认领一条字段更新。只接普通字段路径：`$table`、`$modal` 这类框架命名空间归各自组件管，
    /// 混进表单提交面会把表格状态一起写进数据库。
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
        let claimed =
            matches!(event.operation, ComponentOperation::Update { .. }) && !path.starts_with('$');
        self.dirty |= claimed;
        claimed
    }

    /// 组件 state。runtime 再把 field store 并到它上面渲染。
    pub fn state(&self) -> Value {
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

    /// 校验并产出提交面。校验失败时错误已经写进事件上下文，返回 `None`。
    pub fn submit(
        &self,
        validator: &Validator,
        dehydrator: &Dehydrator,
        ctx: &mut EventCtx<'_>,
    ) -> Option<Value> {
        self.submit_localized(validator, dehydrator, ctx, &Locale::en())
    }

    /// 同 `submit`，校验失败文案按 mount 时协商出的 `locale` 取内置文案。
    pub fn submit_localized(
        &self,
        validator: &Validator,
        dehydrator: &Dehydrator,
        ctx: &mut EventCtx<'_>,
        locale: &Locale,
    ) -> Option<Value> {
        let state = self.current(ctx.fields());
        let errors = validator.run_localized(&state, ctx.viewer(), RenderOperation::Event, locale);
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
) -> Html {
    let mut actions = Schema::new().component(submit);
    if let Some(cancel) = cancel {
        actions = actions.component(cancel);
    }
    HtmlDiv::new()
        .class(ElementKind::RESOURCE_FORM.default_classes())
        .child(ctx.render(schema))
        .child(
            HtmlDiv::new()
                .class(ElementKind::RESOURCE_FORM_ACTIONS.default_classes())
                .child(ctx.render(actions)),
        )
        .to_html()
}

fn object() -> Value {
    Value::Object(Map::new())
}
