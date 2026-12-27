//! `ResourceAction::with_preview()` 与 `OperationAction::preview()` 两步预览确认执行逻辑。

use super::backend::{ActionDispatch, RawOperationRequest};
use super::execute::ActionOutcome;
use super::state::PendingActionPreview;
use super::submit::PreparedSubmit;
use super::target::raw_target_of;
use super::{ActionScope, ActionState, ActionTarget, ResourceAction};
use crate::fly::{ResourceContract, ResourceError};
use crate::sdui::{EventCtx, IntoClosure, modal_field};
use serde_json::Value;
use std::collections::BTreeMap;

impl ResourceAction {
    /// 开启原生两步预览确认：第 1 步先调用预览展示影响摘要，第 2 步确认后再执行动作。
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
        if let (ActionScope::Record, ActionTarget::Bulk(ids)) = (action.scope, &target) {
            return self
                .preview_each(resource, action, ids, &key, selection, ctx)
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
        let preview = match &action.dispatch {
            ActionDispatch::Operation(backend) => {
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
                backend.preview(&req).await?
            }
            ActionDispatch::HostContract | ActionDispatch::Procedure(_) => {
                resource
                    .preview_action(ctx.viewer(), &action.name, &target, &prepared.data)
                    .await?
            }
        };
        if let Some(preview) = preview {
            self.previews.insert(
                key.clone(),
                PendingActionPreview {
                    target: raw_target_of(&target),
                    data: prepared.data,
                    success_message: prepared.success_message,
                    confirm_token: preview.confirm_token.clone(),
                    confirm_tokens: BTreeMap::new(),
                },
            );
            ctx.write_field(modal_field(&key, "$confirm"), preview.to_confirm_json());
            return Ok((ActionOutcome::NoReload, None));
        }
        if matches!(action.dispatch, ActionDispatch::Operation(_)) {
            return Err(Self::denied());
        }
        self.previews.remove(&key);
        ctx.write_field(modal_field(&key, "$confirm"), Value::Null);
        self.run_prepared(resource, action, &target, &key, prepared, None, ctx)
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
        if pending.target != raw_target_of(&target) {
            self.previews.remove(&key);
            ctx.write_field(modal_field(&key, "$confirm"), Value::Null);
            return Err(Self::denied());
        }
        let prepared = PreparedSubmit {
            data: pending.data.clone(),
            success_message: pending.success_message.clone(),
        };
        if let (ActionScope::Record, ActionTarget::Bulk(ids)) = (action.scope, &target) {
            if !matches!(action.dispatch, ActionDispatch::Operation(_)) {
                self.authorize_target(resource, action, &target, ctx)
                    .await?;
            }
            let result = self
                .run_each_prepared(
                    resource,
                    action,
                    ids,
                    &key,
                    prepared,
                    &pending.confirm_tokens,
                    ctx,
                )
                .await?;
            if matches!(
                result.0,
                ActionOutcome::Succeeded | ActionOutcome::BulkCallFailed
            ) {
                self.previews.remove(&key);
                ctx.write_field(modal_field(&key, "$confirm"), Value::Null);
            }
            return Ok(result);
        }
        if let ActionDispatch::Operation(backend) = &action.dispatch {
            let req = RawOperationRequest {
                viewer: ctx.viewer().clone(),
                target: raw_target_of(&target),
                data: pending.data.clone(),
                idempotency_key: None,
                confirm_token: pending.confirm_token.clone(),
            };
            if !backend.authorize_submission(&req).await? {
                return Err(Self::denied());
            }
        } else {
            self.authorize_target(resource, action, &target, ctx)
                .await?;
        }
        let result = self
            .run_prepared(
                resource,
                action,
                &target,
                &key,
                prepared,
                pending.confirm_token,
                ctx,
            )
            .await?;
        if result.0 == ActionOutcome::Succeeded {
            self.previews.remove(&key);
            ctx.write_field(modal_field(&key, "$confirm"), Value::Null);
        }
        Ok(result)
    }
}
