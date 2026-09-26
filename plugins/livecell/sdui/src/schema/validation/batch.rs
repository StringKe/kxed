//! schema 级批量校验。handler 在写库之前把一组字段和当前 field store 交给它，
//! 拿回与 `ClosureCtx::validation_error` 同形的错误表，渲染时不必再跑一遍规则。

use crate::schema::field::AsField;
use crate::schema::nested::expand;
use crate::schema::{ClosureCtx, Field};
use crate::{EventContext, RenderOperation, Viewer};
use serde_json::Value;
use std::collections::BTreeMap;

/// 按声明顺序持有一组字段的校验器。字段类型可以各不相同，`AsField` 负责取出通用层。
#[derive(Clone, Default)]
pub struct Validator {
    fields: Vec<Field>,
}

impl Validator {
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
        let empty = BTreeMap::new();
        let ctx = ClosureCtx::for_render(&empty, state, viewer, operation, false);
        self.collect(&ctx)
    }

    /// 在既有渲染上下文里跑规则，供组件在渲染途中自检。
    pub fn run_in(&self, ctx: &ClosureCtx<'_>) -> BTreeMap<String, Vec<String>> {
        self.collect(ctx)
    }

    pub fn is_valid(&self, state: &Value) -> bool {
        self.run(state).is_empty()
    }

    /// 把错误写进事件上下文并返回是否通过。文案与逐条 `invalidate` 走同一条回传通道。
    pub fn report(&self, state: &Value, event: &mut EventContext<'_>) -> bool {
        let errors = self.run_as(state, event.viewer(), RenderOperation::Event);
        let valid = errors.is_empty();
        for (field, messages) in errors {
            for message in messages {
                event.invalidate(field.clone(), message);
            }
        }
        valid
    }

    fn collect(&self, ctx: &ClosureCtx<'_>) -> BTreeMap<String, Vec<String>> {
        let mut errors: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for field in &self.fields {
            collect_one(&mut errors, field, ctx);
            if !field.visible.get(&field.prepare(ctx).ctx()) {
                continue;
            }
            for nested in expand(field, ctx) {
                collect_one(&mut errors, &nested.field, &ctx.for_scope(&nested.scope));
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
