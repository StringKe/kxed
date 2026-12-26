use super::backend::{ActionDispatch, RawOperationRequest};
use super::bulk::{BulkReport, format_bulk_report};
use super::preview::CallPhase;
use super::procedure::{self, denied};
use super::submit::PreparedSubmit;
use super::target::raw_target_of;
use super::{ActionScope, ActionState, ActionTarget, ResourceAction};
use crate::fly::resource::access::authorize_bounded;
use crate::fly::resource::feedback::notify_error;
use crate::fly::{ResourceContract, ResourceError};
use crate::sdui::actions::modal_open_field;
use crate::sdui::{
    ComponentEvent, ComponentOperation, EventCtx, FormState, modal_field, modal_scope,
};
use serde_json::Value;

#[derive(PartialEq, Eq)]
pub(crate) enum ActionOutcome {
    Succeeded,
    NoReload,
    BulkCallFailed,
}

impl ActionState {
    /// None 表示不归 Resource action 处理；false 包含授权、校验或业务失败。
    /// `selection` 是应用这次调用时表格的选中集合，没有表格的页面传 None，批量动作因此一律拒绝。
    pub async fn dispatch<R: ResourceContract>(
        &mut self,
        resource: &R,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
        selection: Option<&[String]>,
    ) -> Option<bool> {
        self.dispatch_outcome(resource, event, ctx, selection)
            .await
            .map(|outcome| outcome == ActionOutcome::Succeeded)
    }

    pub(super) fn modal_key(&self, action: &ResourceAction, params: &[Value]) -> Option<String> {
        action.effective_modal().map(|_| {
            let record = params
                .first()
                .and_then(Value::as_str)
                .filter(|_| action.scope == ActionScope::Record);
            self.action_key(&action.name, record)
        })
    }

    fn called_action(&self, event: &ComponentEvent) -> Option<&ResourceAction> {
        self.match_action_call(&event.target)
            .map(|(idx, _)| &self.actions[idx])
    }

    pub(crate) fn keep_modal(
        &self,
        event: &ComponentEvent,
        error: &ResourceError,
        ctx: &mut EventCtx<'_>,
    ) {
        let ComponentOperation::Call { params, .. } = &event.operation else {
            return;
        };
        if error.is_retryable()
            && let Some(key) = self
                .called_action(event)
                .and_then(|action| self.modal_key(action, params))
        {
            ctx.add_error(modal_scope(&key), error.localized_message(&ctx));
        }
    }

    pub(crate) async fn dispatch_outcome<R: ResourceContract>(
        &mut self,
        resource: &R,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
        selection: Option<&[String]>,
    ) -> Option<ActionOutcome> {
        let ComponentOperation::Call { params, .. } = &event.operation else {
            return None;
        };
        let (idx, phase) = self.match_action_call(&event.target)?;
        let action = self.actions[idx].clone();
        if phase == CallPhase::PreviewBack {
            return Some(self.handle_preview_back(&action, params, ctx));
        }
        let modal_key = self.modal_key(&action, params);
        let result = match phase {
            CallPhase::Preview => {
                self.execute_preview(resource, &action, params, ctx, selection)
                    .await
            }
            CallPhase::Execute if action.has_preview() => {
                self.execute_confirmed_preview(resource, &action, params, ctx, selection)
                    .await
            }
            CallPhase::Execute => {
                self.execute(resource, &action, params, ctx, selection)
                    .await
            }
            CallPhase::PreviewBack => unreachable!(),
        };
        let outcome = match result {
            Ok((ActionOutcome::Succeeded, message)) => {
                let completed = message.unwrap_or_else(|| action.success_text(&ctx));
                if let Some(key) = modal_key {
                    let scope = modal_scope(&key);
                    if let Some(form) = self.forms.get_mut(&key) {
                        *form = FormState::scoped(scope.clone());
                    }
                    self.previews.remove(&key);
                    ctx.write_field(modal_field(&key, "$confirm"), Value::Null);
                    ctx.write_field(modal_open_field(&key), Value::Bool(false));
                    ctx.write_field(scope, Value::Object(Default::default()));
                }
                let has_feedback = resource
                    .feedback()
                    .is_some_and(|store| store.has_pending(ctx.viewer()));
                if !has_feedback {
                    ctx.notify("success", completed);
                }
                ActionOutcome::Succeeded
            }
            Ok((outcome, _)) => outcome,
            Err(error) => {
                if let Some(key) = modal_key {
                    super::apply_action_call_error(&action, &key, &error, ctx, true);
                } else {
                    notify_error(ctx, &error);
                }
                let ids = params
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .chain(selection.into_iter().flatten().cloned());
                crate::fly::resource::denied::report_on(
                    resource,
                    ctx.viewer(),
                    &error,
                    &action.name,
                    ids,
                )
                .await;
                ActionOutcome::NoReload
            }
        };
        Some(outcome)
    }

    async fn execute<R: ResourceContract>(
        &self,
        resource: &R,
        action: &ResourceAction,
        params: &[Value],
        ctx: &mut EventCtx<'_>,
        selection: Option<&[String]>,
    ) -> Result<(ActionOutcome, Option<String>), ResourceError> {
        let (target, key, selected) = self.target::<R>(action, params, selection)?;
        if let (ActionScope::Record, ActionTarget::Bulk(ids)) = (action.scope, &target) {
            return self
                .run_each(resource, action, ids, &key, selection, ctx)
                .await;
        }
        let raw_id = (action.scope == ActionScope::Record)
            .then(|| params.first().and_then(Value::as_str))
            .flatten();
        if !matches!(action.dispatch, ActionDispatch::Operation(_)) {
            self.authorize_target(resource, action, &target, ctx)
                .await?;
        }
        let Some(prepared) = self.prepare_submit(action, &key, raw_id, selection, selected, ctx)?
        else {
            if matches!(action.dispatch, ActionDispatch::HostContract) {
                crate::fly::resource::denied::rejected_on(
                    resource,
                    ctx.viewer(),
                    &action.name,
                    crate::SubmitRejectionKind::Validation,
                    super::target_ids(&target),
                    ctx.error_fields(),
                )
                .await;
            }
            return Ok((ActionOutcome::NoReload, None));
        };
        if let ActionDispatch::Operation(backend) = &action.dispatch {
            let req = RawOperationRequest {
                viewer: ctx.viewer().clone(),
                target: raw_target_of(&target),
                data: prepared.data.clone(),
                idempotency_key: None,
                confirm_token: None,
            };
            if !backend.authorize_submission(&req).await? {
                return Err(Self::denied());
            }
        }
        self.run_prepared(resource, action, &target, &key, prepared, None, ctx)
            .await
    }

    pub(super) async fn authorize_target<R: ResourceContract>(
        &self,
        resource: &R,
        action: &ResourceAction,
        target: &ActionTarget<R::Id>,
        ctx: &EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        match &action.dispatch {
            ActionDispatch::Procedure(_) => {
                let grants = self.allowed.get(&action.name).ok_or_else(denied)?;
                let granted = match target {
                    ActionTarget::Page => grants.contains(&None),
                    ActionTarget::Record(id) => grants.contains(&Some(id.to_string())),
                    ActionTarget::Bulk(ids) => {
                        ids.iter().all(|id| grants.contains(&Some(id.to_string())))
                    }
                };
                granted.then_some(()).ok_or_else(denied)
            }
            ActionDispatch::Operation(backend) => {
                let raw = raw_target_of(target);
                if !backend.authorize(ctx.viewer(), &raw).await? {
                    return Err(Self::denied());
                }
                Ok(())
            }
            ActionDispatch::HostContract => {
                let ids: Vec<Option<&R::Id>> = match target {
                    ActionTarget::Page => vec![None],
                    ActionTarget::Record(id) => vec![Some(id)],
                    ActionTarget::Bulk(ids) => ids.iter().map(Some).collect(),
                };
                let viewer = ctx.viewer();
                let granted = authorize_bounded(
                    ids.into_iter()
                        .map(|id| resource.authorize_action(viewer, &action.name, id)),
                )
                .await?;
                if granted.contains(&false) {
                    return Err(Self::denied());
                }
                Ok(())
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_prepared<R: ResourceContract>(
        &self,
        resource: &R,
        action: &ResourceAction,
        target: &ActionTarget<R::Id>,
        key: &str,
        prepared: PreparedSubmit,
        confirm_token: Option<String>,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(ActionOutcome, Option<String>), ResourceError> {
        match &action.dispatch {
            ActionDispatch::Procedure(proc_name) => {
                let input = procedure::input(prepared.data, target);
                let procedures = ctx.procedures().map_err(|_| procedure::missing_runner())?;
                let called = procedures
                    .call(*proc_name, input)
                    .await
                    .map_err(ResourceError::from);
                match called {
                    Ok(value) if action.scope == ActionScope::Bulk => {
                        if let Some(report) =
                            BulkReport::from_procedure_value(&value).filter(BulkReport::has_failure)
                        {
                            let message = format_bulk_report(&report, None, ctx);
                            ctx.add_error(modal_scope(key), message.clone());
                            ctx.notify("warning", message);
                            return Ok((ActionOutcome::BulkCallFailed, None));
                        }
                        Ok((ActionOutcome::Succeeded, Some(prepared.success_message)))
                    }
                    Ok(_) => Ok((ActionOutcome::Succeeded, Some(prepared.success_message))),
                    Err(error) => Ok((Self::call_outcome(action, key, Err(error), ctx), None)),
                }
            }
            ActionDispatch::Operation(backend) => {
                let req = RawOperationRequest {
                    viewer: ctx.viewer().clone(),
                    target: raw_target_of(target),
                    data: prepared.data.clone(),
                    idempotency_key: None,
                    confirm_token,
                };
                let called = backend.execute(&req).await;
                if called.is_ok() && !backend.has_audit() {
                    let ids = super::target_ids(target);
                    crate::fly::resource::audit::record_mutation::<R>(
                        ctx.viewer(),
                        &action.name,
                        ids,
                        &prepared.data,
                    )
                    .await;
                }
                let outcome = Self::call_outcome(action, key, called, ctx);
                Ok((outcome, Some(prepared.success_message)))
            }
            ActionDispatch::HostContract => {
                let called = resource
                    .run_action(ctx.viewer(), &action.name, target, &prepared.data)
                    .await;
                if called.is_ok() {
                    let ids = super::target_ids(target);
                    crate::fly::resource::audit::record_mutation::<R>(
                        ctx.viewer(),
                        &action.name,
                        ids,
                        &prepared.data,
                    )
                    .await;
                }
                let outcome = Self::call_outcome(action, key, called, ctx);
                Ok((outcome, Some(prepared.success_message)))
            }
        }
    }
}
