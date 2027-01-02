use super::submit::apply_action_call_error;
use super::{ActionScope, ActionState, ResourceAction};
use crate::sdui::fields::select::async_options::{self, ASYNC_OPTIONS_KEY};
use crate::sdui::{
    ClosureCtx, ComponentEvent, ComponentOperation, EventCtx, FormState, RenderOperation, Schema,
    modal_field, modal_scope,
};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

impl ActionState {
    pub(super) fn match_modal_event_key(&self, event: &ComponentEvent) -> Option<String> {
        let path = match &event.operation {
            ComponentOperation::Update { .. } => event.target.strip_prefix("field:")?,
            ComponentOperation::Call { params, .. }
                if event.target == crate::sdui::FIELD_LOAD_MORE =>
            {
                params.first().and_then(Value::as_str)?
            }
            _ => return None,
        };
        self.forms
            .keys()
            .find(|key| {
                let scope = modal_scope(key);
                path.strip_prefix(scope.as_str())
                    .is_some_and(|rest| rest.starts_with('.'))
            })
            .cloned()
    }

    pub(super) fn find_action_for_key<'a>(
        &'a self,
        key: &'a str,
    ) -> Option<(&'a ResourceAction, Option<&'a str>)> {
        for action in &self.actions {
            let base = self.action_key(&action.name, None);
            if key == base {
                return Some((action, None));
            }
            if action.scope == ActionScope::Record
                && let Some(rest) = key.strip_prefix(&base)
                && let Some(record_id) = rest.strip_prefix(':')
            {
                return Some((action, Some(record_id)));
            }
        }
        None
    }

    pub(super) fn is_slide_over(&self, key: &str, ctx: &EventCtx<'_>) -> bool {
        let Some((action, record_id)) = self.find_action_for_key(key) else {
            return false;
        };
        let errors = BTreeMap::new();
        let record = record_id.and_then(|id| self.record_values.get(id));
        let mut eval_ctx = ClosureCtx::for_render(
            &errors,
            record.unwrap_or(&Value::Null),
            ctx.viewer(),
            RenderOperation::Event,
            false,
        )
        .with_language(ctx.locale(), ctx.catalog());
        if let Some(record) = record {
            eval_ctx = eval_ctx.with_record(record);
        }
        action.action.is_slide_over(&eval_ctx)
    }

    pub(super) fn resolve_modal_schema(
        &mut self,
        key: &str,
        ctx: &EventCtx<'_>,
        prefill_from_record: bool,
    ) -> Option<(ResourceAction, Schema)> {
        let (action, record_id) = self.find_action_for_key(key)?;
        let action = action.clone();
        let schema_source = action.action.modal_form()?;
        let record_snapshot = record_id.and_then(|id| self.record_values.get(id)).cloned();
        if prefill_from_record
            && action.fills_from_record()
            && let Some(ref record) = record_snapshot
            && let Some(form) = self.forms.get_mut(key)
            && form.initial().as_object().is_some_and(Map::is_empty)
        {
            form.fill(record.clone());
        }
        let form_state = self.modal_form_state(key, &action, record_snapshot.as_ref(), ctx);
        let errors = BTreeMap::new();
        let mut eval_ctx = ClosureCtx::for_render(
            &errors,
            &form_state,
            ctx.viewer(),
            RenderOperation::Event,
            false,
        )
        .with_language(ctx.locale(), ctx.catalog());
        if let Some(ref record) = record_snapshot {
            eval_ctx = eval_ctx.with_record(record);
        }
        let schema = schema_source.get(&eval_ctx);
        Some((action, schema))
    }

    fn modal_form_state(
        &self,
        key: &str,
        action: &ResourceAction,
        record_snapshot: Option<&Value>,
        ctx: &EventCtx<'_>,
    ) -> Value {
        let Some(form) = self.forms.get(key) else {
            return Value::Object(Map::new());
        };
        if action.fills_from_record()
            && let Some(record) = record_snapshot
            && form.initial().as_object().is_some_and(Map::is_empty)
        {
            let mut prefilled = FormState::scoped(modal_scope(key));
            prefilled.fill(record.clone());
            return prefilled.current(ctx.fields());
        }
        form.current(ctx.fields())
    }

    pub(super) async fn load_modal_async_options(&mut self, key: &str, ctx: &mut EventCtx<'_>) {
        let Some((action, schema)) = self.resolve_modal_schema(key, ctx, true) else {
            return;
        };
        let record_snapshot = self
            .find_action_for_key(key)
            .and_then(|(_, record_id)| record_id)
            .and_then(|id| self.record_values.get(id))
            .cloned();
        let form_state = self.modal_form_state(key, &action, record_snapshot.as_ref(), ctx);
        match async_options::load_schema_options_with_state(
            &schema,
            ctx.viewer(),
            &*ctx,
            &form_state,
            ctx.procedures().ok(),
        )
        .await
        {
            Ok(options) => {
                if let Some(form) = self.forms.get_mut(key) {
                    form.set_async_options(options);
                }
                self.sync_modal_async_options_to_store(key, ctx);
            }
            Err(error) => {
                apply_action_call_error(&action, key, &error, ctx, false);
            }
        }
    }

    pub(super) async fn refresh_modal_async_options_after_change(
        &mut self,
        key: &str,
        action: &ResourceAction,
        schema: &Schema,
        ctx: &mut EventCtx<'_>,
    ) {
        let record_snapshot = self
            .find_action_for_key(key)
            .and_then(|(_, record_id)| record_id)
            .and_then(|id| self.record_values.get(id))
            .cloned();
        let form_state = self.modal_form_state(key, action, record_snapshot.as_ref(), ctx);
        let need_stateless = self
            .forms
            .get(key)
            .is_some_and(|form| form.async_options().is_empty());
        let mut merged = self
            .forms
            .get(key)
            .map(|form| form.async_options().clone())
            .unwrap_or_default();
        if need_stateless {
            match async_options::load_stateless_schema_options(schema, None, ctx.viewer(), &*ctx)
                .await
            {
                Ok(stateless) => {
                    for (field, options) in stateless {
                        merged.entry(field).or_insert(options);
                    }
                }
                Err(error) => {
                    apply_action_call_error(action, key, &error, ctx, false);
                }
            }
        }
        match async_options::load_unscoped_stateful_schema_options(
            schema,
            None,
            ctx.viewer(),
            &*ctx,
            &form_state,
        )
        .await
        {
            Ok(stateful) => {
                for (field, options) in stateful {
                    merged.insert(field, options);
                }
            }
            Err(error) => {
                apply_action_call_error(action, key, &error, ctx, false);
            }
        }
        if let Some(form) = self.forms.get_mut(key) {
            form.set_async_options(merged);
        }
        self.sync_modal_async_options_to_store(key, ctx);
    }

    pub(super) fn sync_modal_async_options_to_store(&self, key: &str, ctx: &mut EventCtx<'_>) {
        let Some(form) = self.forms.get(key) else {
            return;
        };
        if !form.async_options().is_empty() {
            ctx.write_field(
                modal_field(key, ASYNC_OPTIONS_KEY),
                Value::Object(form.async_options().clone()),
            );
        }
    }
}
