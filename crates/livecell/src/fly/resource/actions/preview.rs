//! `ResourceAction::with_preview()` 两步预览确认执行逻辑。

use super::bulk::{format_bulk_report, BulkReport};
use super::execute::ActionOutcome;
use super::procedure;
use super::state::PendingActionPreview;
use super::submit::PreparedSubmit;
use super::{ActionScope, ActionState, ActionTarget, ResourceAction};
use crate::fly::resource::access::authorize_bounded;
use crate::fly::{ResourceContract, ResourceError};
use crate::sdui::{modal_field, modal_scope, EventCtx, IntoClosure};
use serde_json::Value;

impl ResourceAction {
    /// 开启原生两步预览确认：第 1 步先调用 `preview_action` 展示影响摘要，第 2 步确认后再执行 `run_action`。
    #[must_use]
    pub fn with_preview(mut self) -> Self {
        self.with_preview = true;
        self
    }

    /// 两步预览第 1 步的提交按钮文案（如「预览影响」）。
    #[must_use]
    pub fn preview_submit_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.preview_submit_label = Some(label.into_closure());
        self
    }

    /// 两步预览第 2 步的确认执行按钮文案（如「确认执行」）。
    #[must_use]
    pub fn preview_confirm_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.preview_confirm_label = Some(label.into_closure());
        self
    }

    pub(crate) fn effective_modal(&self) -> Option<crate::sdui::Modal> {
        if let Some(modal) = &self.modal {
            return Some(self.apply_preview_to_modal(modal.clone()));
        }
        if let Some(schema) = self.action.modal_form() {
            let mut modal = crate::sdui::Modal::default().schema(schema);
            if self.action.fills_from_record() {
                modal = modal.fill_from_record();
            }
            return Some(self.apply_preview_to_modal(modal));
        }
        self.with_preview
            .then(|| self.apply_preview_to_modal(crate::sdui::Modal::default()))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CallPhase {
    Execute,
    Preview,
    PreviewBack,
}

impl ActionState {
    pub(super) fn match_action_call(&self, target: &str) -> Option<(usize, CallPhase)> {
        for (idx, action) in self.actions.iter().enumerate() {
            let method = self.method_for(&action.name);
            if target == method {
                return Some((idx, CallPhase::Execute));
            }
            if action.has_preview() {
                if target == ResourceAction::preview_method(&method) {
                    return Some((idx, CallPhase::Preview));
                }
                if target == ResourceAction::preview_back_method(&method) {
                    return Some((idx, CallPhase::PreviewBack));
                }
            }
        }
        None
    }

    pub(super) fn handle_preview_back(
        &mut self,
        action: &ResourceAction,
        params: &[Value],
        ctx: &mut EventCtx<'_>,
    ) -> ActionOutcome {
        let record = params
            .first()
            .and_then(Value::as_str)
            .filter(|_| action.scope == ActionScope::Record);
        let key = self.action_key(&action.name, record);
        self.previews.remove(&key);
        ctx.write_field(modal_field(&key, "$confirm"), Value::Null);
        ActionOutcome::NoReload
    }

    pub(super) async fn execute_preview<R: ResourceContract>(
        &mut self,
        resource: &R,
        action: &ResourceAction,
        params: &[Value],
        ctx: &mut EventCtx<'_>,
        selection: Option<&[String]>,
    ) -> Result<(ActionOutcome, Option<String>), ResourceError> {
        let (target, key, selected) = self.target::<R>(action, params, selection)?;
        let raw_id = (action.scope == ActionScope::Record)
            .then(|| params.first().and_then(Value::as_str))
            .flatten();
        self.authorize_target(resource, action, &target, ctx)
            .await?;
        let Some(prepared) = self.prepare_submit(action, &key, raw_id, selection, selected, ctx)?
        else {
            let target_ids = target_id_strings(&target);
            crate::fly::resource::denied::rejected_on(
                resource,
                ctx.viewer(),
                &action.name,
                crate::SubmitRejectionKind::Validation,
                target_ids,
                ctx.error_fields(),
            )
            .await;
            return Ok((ActionOutcome::NoReload, None));
        };
        if let Some(preview) = resource
            .preview_action(ctx.viewer(), &action.name, &target, &prepared.data)
            .await?
        {
            self.previews.insert(
                key.clone(),
                PendingActionPreview {
                    data: prepared.data,
                    success_message: prepared.success_message,
                },
            );
            ctx.write_field(modal_field(&key, "$confirm"), preview.to_confirm_json());
            return Ok((ActionOutcome::NoReload, None));
        }
        self.previews.remove(&key);
        ctx.write_field(modal_field(&key, "$confirm"), Value::Null);
        self.run_prepared(resource, action, &target, &key, prepared, ctx)
            .await
    }

    pub(super) async fn execute_confirmed_preview<R: ResourceContract>(
        &mut self,
        resource: &R,
        action: &ResourceAction,
        params: &[Value],
        ctx: &mut EventCtx<'_>,
        selection: Option<&[String]>,
    ) -> Result<(ActionOutcome, Option<String>), ResourceError> {
        let (target, key, _) = self.target::<R>(action, params, selection)?;
        let Some(pending) = self.previews.get(&key).cloned() else {
            return Err(Self::denied());
        };
        self.authorize_target(resource, action, &target, ctx)
            .await?;
        let prepared = super::submit::PreparedSubmit {
            data: pending.data,
            success_message: pending.success_message,
        };
        let result = self
            .run_prepared(resource, action, &target, &key, prepared, ctx)
            .await?;
        if result.0 == ActionOutcome::Succeeded {
            self.previews.remove(&key);
            ctx.write_field(modal_field(&key, "$confirm"), Value::Null);
        }
        Ok(result)
    }

    async fn authorize_target<R: ResourceContract>(
        &self,
        resource: &R,
        action: &ResourceAction,
        target: &ActionTarget<R::Id>,
        ctx: &EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        if action.procedure.is_some() {
            let grants = self
                .allowed
                .get(&action.name)
                .ok_or_else(super::procedure::denied)?;
            let granted = match target {
                ActionTarget::Page => grants.contains(&None),
                ActionTarget::Record(id) => grants.contains(&Some(id.to_string())),
                ActionTarget::Bulk(ids) => {
                    ids.iter().all(|id| grants.contains(&Some(id.to_string())))
                }
            };
            return granted.then_some(()).ok_or_else(super::procedure::denied);
        }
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

    async fn run_prepared<R: ResourceContract>(
        &self,
        resource: &R,
        action: &ResourceAction,
        target: &ActionTarget<R::Id>,
        key: &str,
        prepared: PreparedSubmit,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(ActionOutcome, Option<String>), ResourceError> {
        if let Some(procedure) = action.procedure {
            let input = procedure::input(prepared.data, target);
            let procedures = ctx.procedures().map_err(|_| procedure::missing_runner())?;
            let called = procedures
                .call(procedure, input)
                .await
                .map_err(ResourceError::from);
            return match called {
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
            };
        }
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

fn target_id_strings<I: std::fmt::Display>(target: &ActionTarget<I>) -> Vec<String> {
    match target {
        ActionTarget::Page => Vec::new(),
        ActionTarget::Record(id) => vec![id.to_string()],
        ActionTarget::Bulk(ids) => ids.iter().map(ToString::to_string).collect(),
    }
}
