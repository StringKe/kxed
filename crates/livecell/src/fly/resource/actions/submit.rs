use super::bulk::format_bulk_report;
use super::execute::ActionOutcome;
use super::{ActionScope, ActionState, ResourceAction};
use crate::fly::ResourceError;
use crate::fly::panel::PanelDefaults;
use crate::fly::resource::feedback::{add_field_errors, notify_error};
use crate::sdui::actions::modal_open_field;
use crate::sdui::{
    ClosureCtx, ComponentEvent, ComponentOperation, EventCtx, FormState, PageLanguage,
    RenderOperation, modal_field, modal_scope,
};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub(super) struct PreparedSubmit {
    pub data: Value,
    pub success_message: String,
}

impl ActionState {
    pub fn apply(&mut self, event: &ComponentEvent, ctx: &mut EventCtx<'_>) -> bool {
        if let ComponentOperation::Update { value } = &event.operation
            && crate::sdui::value::boolean_state(Some(value)) == Some(false)
            && let Some(key) = self
                .forms
                .keys()
                .find(|key| {
                    event.target.strip_prefix("field:") == Some(modal_open_field(key).as_str())
                })
                .cloned()
        {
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
            return true;
        }
        let mut matched_key = None;
        for (key, form) in &mut self.forms {
            if form.apply(event, ctx.fields()) {
                matched_key = Some(key.clone());
                break;
            }
        }
        if let Some(key) = matched_key {
            if self.previews.remove(&key).is_some() {
                ctx.write_field(modal_field(&key, "$confirm"), Value::Null);
            }
            return true;
        }
        false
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
        let scope = action.scope;
        if scope == ActionScope::Bulk
            && let Some(report) = error.bulk_report()
        {
            let message = format_bulk_report(report, Some(&error), ctx);
            ctx.add_error(modal_scope(key), message.clone());
            ctx.notify(error.level(), message);
            return ActionOutcome::BulkCallFailed;
        }
        apply_action_call_error(action, key, &error, ctx, scope == ActionScope::Bulk);
        match scope {
            ActionScope::Bulk => ActionOutcome::BulkCallFailed,
            _ => ActionOutcome::NoReload,
        }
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
