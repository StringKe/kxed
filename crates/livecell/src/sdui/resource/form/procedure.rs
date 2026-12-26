//! 绑定 procedure 的表单提交、即时校验与远程选项加载。

use super::FormState;
use crate::sdui::fields::remote_options;
use crate::sdui::schema::derived::{FieldSet, covers};
use crate::sdui::schema::{ClosureCtx, Dehydrator, IntoSchema, OptionsTrigger, Schema};
use crate::sdui::{
    ComponentEvent, ComponentOperation, EventCtx, FieldErrors, LiveError, LiveResult,
};
use serde_json::Value;
use std::collections::BTreeMap;

impl FormState {
    /// 绑定 procedure 的表单提交：脱水后调用 `Schema::bind` 的 procedure。校验失败时字段错误已写进事件上下文，返回 `Ok(None)`。
    pub async fn call(&self, schema: &Schema, ctx: &mut EventCtx<'_>) -> LiveResult<Option<Value>> {
        let (name, input) = self.prepare_bound(schema, ctx)?;
        match ctx.procedures()?.call(name, input).await {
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
        let (name, input) = self.prepare_bound(schema, ctx)?;
        match ctx.procedures()?.validate(name, input).await {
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

    fn prepare_bound(
        &self,
        schema: &Schema,
        ctx: &EventCtx<'_>,
    ) -> LiveResult<(&'static str, Value)> {
        let name = bound(schema)?;
        let state = self.current(ctx.fields());
        let eval_state = self.evaluation_state(ctx.fields());
        let empty = BTreeMap::new();
        let eval_ctx = Self::event_eval_ctx(&empty, &eval_state, ctx);
        let input = Dehydrator::from_schema(schema.clone()).apply_in(&state, &eval_ctx);
        Ok((name, input))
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
        let Some((procedure, trigger, depends_on)) = remote_procedure(schema, name) else {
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
        let row_scope = super::reactivity_options::row_scope_of(name);
        let context = super::reactivity_options::build_dependency_context(
            &depends_on,
            row_scope.as_deref(),
            &state,
        );
        let (mut options, more) = remote_options::fetch(
            ctx.procedures()?,
            procedure,
            &search,
            page,
            read(name.to_owned()),
            context,
        )
        .await?;
        let initial = self
            .initial
            .as_object_mut()
            .ok_or_else(|| LiveError::internal("form state is not an object"))?;
        if page > 1
            && let Some(Value::Array(loaded)) = initial.remove(&remote_options::options_key(name))
        {
            options.splice(0..0, loaded);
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

fn remote_procedure(
    schema: &Schema,
    name: &str,
) -> Option<(&'static str, OptionsTrigger, Vec<String>)> {
    let mut fields = FieldSet::default();
    fields.source(schema.clone().into_schema());
    fields
        .entries(&ClosureCtx::empty())
        .into_iter()
        .find(|entry| entry.name == name)
        .and_then(|entry| {
            Some((
                entry.field.options_procedure?,
                entry.field.options_trigger,
                entry.field.reactivity.depends_on,
            ))
        })
}

fn bound(schema: &Schema) -> LiveResult<&'static str> {
    schema.procedure().ok_or_else(|| {
        LiveError::internal("the form schema is not bound to a procedure; use Schema::bind")
    })
}
