//! schema 级批量校验。handler 在写库前把一组字段和当前 field store 交给它，拿回与 `ClosureCtx::validation_error` 同形的错误表，渲染时不必再跑一遍规则。

use crate::sdui::schema::derived::{FieldSet, covers, resolve_defaults};
use crate::sdui::schema::field::AsField;
use crate::sdui::schema::{ClosureCtx, Field, IntoSchema};
use crate::sdui::{EventCtx, Language, PageLanguage, RenderOperation, Viewer};
use serde_json::Value;
use std::collections::BTreeMap;

/// 按声明顺序持有一组字段的校验器。字段类型可以各不相同，`AsField` 负责取出通用层。`from_schema` 从表单派生全部字段，`field` 追加或替换同名派生字段，`without` 去掉字段。
#[derive(Clone, Default)]
pub struct Validator {
    fields: FieldSet,
}

impl Validator {
    pub fn new() -> Self {
        Self::default()
    }

    /// 校验 schema 渲染时出现的全部字段，包括非当前页签、非当前步、折叠面板与 Repeater 条目里的字段。不可见容器下的字段不校验。
    pub fn from_schema(schema: impl IntoSchema) -> Self {
        Self::new().schema(schema)
    }

    /// 再追加一份派生来源，同名字段以先出现的为准。
    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.fields.source(schema.into_schema());
        self
    }

    /// 追加字段；与派生字段同名时替换派生的规则。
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

    /// 有字段写了 `.rule(..)`。绑定 procedure 的表单据此拒绝第二份规则。
    pub fn has_rules(&self) -> bool {
        self.fields
            .entries(&ClosureCtx::empty())
            .iter()
            .any(|entry| !entry.field.rules.is_empty())
    }

    /// 不校验名为 `name` 的字段及其子字段。
    pub fn without(mut self, name: impl Into<String>) -> Self {
        self.fields.exclude(name.into());
        self
    }

    /// 以匿名访问者跑一遍全部规则。规则里读 `ctx.viewer()` 时用 `run_as`。
    pub fn run(&self, state: &Value) -> BTreeMap<String, Vec<String>> {
        self.run_as(state, &Viewer::anonymous(), RenderOperation::Event)
    }

    pub fn run_as(
        &self,
        state: &Value,
        viewer: &Viewer,
        operation: RenderOperation,
    ) -> BTreeMap<String, Vec<String>> {
        self.run_localized(state, viewer, operation, &Language::default())
    }

    /// 失败文案按 `page` 的 locale 与应用目录取，与 render 同一查找顺序。事件里传 `EventCtx`，API handler 已知请求语言时传 `LivecellRuntime::language(locale)`。
    pub fn run_localized(
        &self,
        state: &Value,
        viewer: &Viewer,
        operation: RenderOperation,
        page: &impl PageLanguage,
    ) -> BTreeMap<String, Vec<String>> {
        let empty = BTreeMap::new();
        let ctx = ClosureCtx::for_render(&empty, state, viewer, operation, false)
            .with_language(page.locale(), page.catalog());
        self.collect(&ctx)
    }

    /// 在组件已有的 `ClosureCtx` 里跑规则（字段值、viewer 与语言都取自它），供组件在渲染途中自检；从 state 起跑一遍写 `run_localized`。
    pub fn run_in(&self, ctx: &ClosureCtx<'_>) -> BTreeMap<String, Vec<String>> {
        self.collect(ctx)
    }

    pub fn is_valid(&self, state: &Value) -> bool {
        self.run(state).is_empty()
    }

    /// 把错误写进事件上下文并返回是否通过。文案按事件的 page locale 取，与逐条 `add_error` 走同一条回传通道。
    pub fn report(&self, state: &Value, event: &mut EventCtx<'_>) -> bool {
        let errors = self.run_localized(state, event.viewer(), RenderOperation::Event, &*event);
        let valid = errors.is_empty();
        for (field, messages) in errors {
            for message in messages {
                event.add_error(field.clone(), message);
            }
        }
        valid
    }

    /// 不可见容器的子字段没有渲染出来，错误无处显示，跟着容器一起跳过。
    fn collect(&self, ctx: &ClosureCtx<'_>) -> BTreeMap<String, Vec<String>> {
        let mut errors: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut hidden: Vec<String> = Vec::new();
        let (merged, entries) =
            resolve_defaults(ctx.schema_state(), ctx, |c| self.fields.entries(c));
        let effective_ctx = merged
            .as_ref()
            .map(|state| ctx.with_schema_state(state))
            .unwrap_or(*ctx);
        for entry in entries {
            if hidden.iter().any(|prefix| covers(prefix, &entry.name)) {
                continue;
            }
            let scoped = effective_ctx.for_scope(&entry.scope);
            collect_one(&mut errors, &entry.field, &scoped);
            if !entry.field.is_visible(&entry.field.prepare(&scoped).ctx()) {
                hidden.push(entry.name);
            }
        }
        errors
    }
}

fn collect_one(errors: &mut BTreeMap<String, Vec<String>>, field: &Field, ctx: &ClosureCtx<'_>) {
    let messages = field.validate(ctx);
    if messages.is_empty() {
        return;
    }
    errors
        .entry(field.prepare(ctx).name)
        .or_default()
        .extend(messages);
}
