use super::bulk::{BulkReport, format_bulk_report};
use super::execute::ActionOutcome;
use super::{ActionScope, ActionState, ResourceAction};
use crate::fly::ResourceError;
use crate::fly::panel::PanelDefaults;
use crate::fly::resource::feedback::{add_field_errors, notify_error};
use crate::sdui::actions::modal_open_field;
use crate::sdui::fields::select::async_options::{self, ASYNC_OPTIONS_KEY};
use crate::sdui::{
    ClosureCtx, ComponentEvent, ComponentOperation, EventCtx, FormState, PageLanguage,
    RenderOperation, Schema, modal_field, modal_scope,
};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub(super) struct PreparedSubmit {
    pub data: Value,
    pub success_message: String,
}

impl ActionState {
    pub async fn apply(&mut self, event: &ComponentEvent, ctx: &mut EventCtx<'_>) -> bool {
        if let ComponentOperation::Update { value } = &event.operation
            && let Some(open) = crate::sdui::value::boolean_state(Some(value))
            && let Some(key) = self
                .forms
                .keys()
                .find(|key| {
                    event.target.strip_prefix("field:") == Some(modal_open_field(key).as_str())
                })
                .cloned()
        {
            if open {
                self.load_modal_async_options(&key, ctx).await;
            } else {
                let had_preview = self.previews.remove(&key).is_some();
                let has_confirm = ctx
                    .fields()
                    .field_store()
                    .get(modal_scope(&key))
                    .and_then(|scope| scope.get("$confirm"))
                    .is_some_and(|v| !v.is_null());
                if had_preview || has_confirm {
                    ctx.write_field(modal_field(&key, "$confirm"), Value::Null);
                }
            }
            return true;
        }
        let Some(key) = self.match_modal_event_key(event) else {
            return false;
        };
        let resolved = self.resolve_modal_schema(&key, ctx, false);
        let handled = if let Some((action, schema)) = resolved {
            let Some(form) = self.forms.get_mut(&key) else {
                return false;
            };
            match form.handle_schema_event(&schema, event, ctx).await {
                Ok(outcome) if outcome.is_handled() => {
                    if outcome.change().is_some_and(|change| change.is_changed()) {
                        self.refresh_modal_async_options_after_change(&key, &action, &schema, ctx)
                            .await;
                    } else {
                        self.sync_modal_async_options_to_store(&key, ctx);
                    }
                    true
                }
                Ok(_) => false,
                Err(error) => {
                    let err = ResourceError::from(error);
                    apply_action_call_error(&action, &key, &err, ctx, false);
                    true
                }
            }
        } else {
            let Some(form) = self.forms.get_mut(&key) else {
                return false;
            };
            form.apply(event, ctx.fields())
        };
        if handled {
            if self.previews.remove(&key).is_some() {
                ctx.write_field(modal_field(&key, "$confirm"), Value::Null);
            }
            return true;
        }
        false
    }

    fn match_modal_event_key(&self, event: &ComponentEvent) -> Option<String> {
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

    fn find_action_for_key<'a>(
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

    fn resolve_modal_schema(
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

    async fn load_modal_async_options(&mut self, key: &str, ctx: &mut EventCtx<'_>) {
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
            None,
            ctx.viewer(),
            &*ctx,
            &form_state,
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

    async fn refresh_modal_async_options_after_change(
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

    fn sync_modal_async_options_to_store(&self, key: &str, ctx: &mut EventCtx<'_>) {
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

    pub(super) fn prepare_submit(
        &self,
        action: &ResourceAction,
        key: &str,
        raw_id: Option<&str>,
        selection: Option<&[String]>,
        selected: Option<String>,
        ctx: &mut EventCtx<'_>,
    ) -> Result<Option<PreparedSubmit>, ResourceError> {
        let Some(form) = self.forms.get(key) else {
            return Err(Self::denied());
        };
        let record_snapshot = raw_id.and_then(|raw| self.record_values.get(raw));
        // `also_bulk` 的批量调用没有行键：显隐规则按选中的每一行判，开关动作不支持批量。
        let each_row = action.also_bulk && raw_id.is_none();
        // 弹窗字段的显隐与校验也读这条记录，缺了会把用户填的值当成隐藏字段丢掉。
        let needs_record =
            !action.visibility_rules.is_empty() || action.effective_modal().is_some();
        if action.scope == ActionScope::Record
            && ((!each_row && needs_record) || action.toggle.is_some())
            && record_snapshot.is_none()
        {
            return Err(Self::denied());
        }
        let (toggle_injection, success_message) = {
            let errors = BTreeMap::new();
            let empty = Value::Null;
            let root = record_snapshot.unwrap_or(&empty);
            let mut eval_ctx =
                ClosureCtx::for_render(&errors, root, ctx.viewer(), RenderOperation::Event, false)
                    .with_language(ctx.locale(), ctx.catalog());
            if let Some(rec) = record_snapshot {
                eval_ctx = eval_ctx.with_record(rec);
            }
            if (!each_row && !action.is_visible_in(&eval_ctx))
                || !action.action.is_rendered(&eval_ctx)
            {
                return Err(Self::denied());
            }
            if action
                .toggle
                .as_ref()
                .is_some_and(|toggle| !toggle.is_rendered(&eval_ctx))
            {
                return Err(Self::denied());
            }
            if (action.scope == ActionScope::Bulk || each_row)
                && !action.visibility_rules.is_empty()
            {
                for raw in selection.unwrap_or(&[]) {
                    let Some(rec) = self.record_values.get(raw) else {
                        return Err(Self::denied());
                    };
                    let row_ctx = ClosureCtx::for_render(
                        &errors,
                        rec,
                        ctx.viewer(),
                        RenderOperation::Event,
                        false,
                    )
                    .with_language(ctx.locale(), ctx.catalog())
                    .with_record(rec);
                    if !action.is_visible_in(&row_ctx) {
                        return Err(Self::denied());
                    }
                }
            }
            let (toggle_injection, toggle_success) = match &action.toggle {
                Some(toggle) => {
                    let resolved = toggle.resolve_toggle(&eval_ctx);
                    let field = action
                        .value_field
                        .as_deref()
                        .unwrap_or(&resolved.value_field)
                        .to_owned();
                    (Some((field, resolved.next_value)), resolved.success)
                }
                None => (None, None),
            };
            let success_message = action.resolve_success_text(&eval_ctx, &*ctx, toggle_success);
            (toggle_injection, success_message)
        };
        let validator = action.submit_validator();
        let dehydrator = action.submit_dehydrator();
        let submitted = match (action.fills_from_record(), record_snapshot) {
            (true, Some(record)) => {
                let mut prefilled = FormState::scoped(modal_scope(key));
                prefilled.fill(record.clone());
                prefilled.set_async_options(form.async_options().clone());
                prefilled.submit_for_record(&validator, &dehydrator, Some(record), ctx)
            }
            _ => form.submit_for_record(&validator, &dehydrator, record_snapshot, ctx),
        };
        let Some(mut data) = submitted else {
            return Ok(None);
        };
        PanelDefaults::current().normalize_json_text(&mut data);
        if let Some((field, next_value)) = toggle_injection {
            set_object_field(&mut data, &field, next_value);
        } else if let Some(selected) = selected {
            let field = action.value_field.as_deref().unwrap_or("value");
            set_object_field(&mut data, field, Value::String(selected));
        }
        apply_preset_values(&mut data, &action.preset_values);
        Ok(Some(PreparedSubmit {
            data,
            success_message,
        }))
    }

    pub(super) fn call_outcome(
        action: &ResourceAction,
        key: &str,
        called: Result<(), ResourceError>,
        ctx: &mut EventCtx<'_>,
    ) -> ActionOutcome {
        let Err(error) = called else {
            return ActionOutcome::Succeeded;
        };
        if action.scope == ActionScope::Bulk {
            if let Some(report) = error.bulk_report() {
                return Self::bulk_failed(report, Some(&error), ctx);
            }
            // 弹窗里的字段没通过业务校验等于还没执行，留着弹窗让用户改；其余错误可能已经写入了一部分。
            if error.field().is_none() || !action.modal_shows(&error) {
                notify_error(ctx, &error);
                return ActionOutcome::BulkCallFailed { failed: Vec::new() };
            }
        }
        apply_action_call_error(action, key, &error, ctx, false);
        ActionOutcome::NoReload
    }

    /// 只发通知，不登记校验错误：浏览器收到校验错误就不收起气泡与弹窗。
    pub(super) fn bulk_failed(
        report: &BulkReport,
        error: Option<&ResourceError>,
        ctx: &mut EventCtx<'_>,
    ) -> ActionOutcome {
        let message = format_bulk_report(report, error, ctx);
        ctx.notify(error.map_or("warning", ResourceError::level), message);
        // 回滚或中途停下时，没生效的记录不止 `failed` 这几条，只勾着它们会误导，整份清空。
        let failed = match report.rolled_back || report.unattempted > 0 {
            true => Vec::new(),
            false => report.failed.iter().map(|item| item.id.clone()).collect(),
        };
        ActionOutcome::BulkCallFailed { failed }
    }

    /// 填过的内容留在 store 里，批量没有整批成功时重试不用重填；整批成功再调 `reset_modal_input`。
    pub(super) fn close_modal(&mut self, key: &str, ctx: &mut EventCtx<'_>) {
        self.previews.remove(key);
        ctx.write_field(modal_field(key, "$confirm"), Value::Null);
        ctx.write_field(modal_open_field(key), Value::Bool(false));
    }

    pub(super) fn reset_modal_input(&mut self, key: &str, ctx: &mut EventCtx<'_>) {
        let scope = modal_scope(key);
        if let Some(form) = self.forms.get_mut(key) {
            *form = FormState::scoped(scope.clone());
        }
        ctx.write_field(scope, Value::Object(Default::default()));
    }
}

/// 把动作执行错误落到 Modal 对应字段或作用域错误区；若无对应 Modal 承载（或 `force_notify` 为真）则同步弹通知。
pub(crate) fn apply_action_call_error(
    action: &ResourceAction,
    key: &str,
    error: &ResourceError,
    ctx: &mut EventCtx<'_>,
    force_notify: bool,
) {
    let message = error.localized_message(&ctx);
    match error.field() {
        Some(field) => add_field_errors(
            ctx,
            error,
            |name: &str| modal_field(key, name),
            field,
            message,
        ),
        None => ctx.add_error(modal_scope(key), message),
    }
    if force_notify || !action.modal_shows(error) {
        notify_error(ctx, error);
    }
}

pub(crate) fn apply_preset_values(data: &mut Value, presets: &Map<String, Value>) {
    for (field, value) in presets {
        set_object_field(data, field, value.clone());
    }
}

fn set_object_field(data: &mut Value, field: &str, value: Value) {
    if !data.is_object() {
        *data = Value::Object(Map::new());
    }
    if let Some(map) = data.as_object_mut() {
        map.insert(field.to_owned(), value);
    }
}
