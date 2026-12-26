//! 脱离 `ResourceContract` 的独立动作执行（供 `FlyTable` 等自定义页表格复用 `OperationAction` 与 `procedure`）。

use super::backend::{
    ActionDispatch, RawActionTarget, RawOperationRequest, collect_operation_checks,
};
use super::bulk::{BulkReport, format_bulk_report};
use super::execute::ActionOutcome;
use super::preview::CallPhase;
use super::procedure::{self, Judge, denied};
use super::state::PendingActionPreview;
use super::{ActionScope, ActionState, ActionTarget, ResourceAction};
use crate::fly::ResourceError;
use crate::fly::resource::access::{authorize_bounded, settle_row};
use crate::fly::resource::feedback::notify_error;
use crate::sdui::actions::modal_open_field;
use crate::sdui::{
    ComponentEvent, ComponentOperation, EventCtx, FormState, ProcedureRunner, Viewer, modal_field,
    modal_scope,
};
use futures_util::FutureExt;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

impl ActionState {
    /// 脱离 `ResourceContract` 的独立刷新（仅处理自包含 `OperationAction` 与 `procedure`）。
    pub async fn refresh_standalone(
        &mut self,
        viewer: &Viewer,
        runner: Option<&dyn ProcedureRunner>,
        records: impl IntoIterator<Item = String>,
        bulk: bool,
    ) -> Result<(), ResourceError> {
        let judge = Judge { viewer, runner };
        let mut allowed: BTreeMap<String, BTreeSet<Option<String>>> = BTreeMap::new();
        for action in &self.actions {
            if allowed
                .insert(action.name.clone(), BTreeSet::new())
                .is_some()
            {
                return Err(ResourceError::failed("Duplicate resource action name"));
            }
        }
        let records: BTreeSet<String> = records.into_iter().collect();
        let mut op_checks: Vec<(&ResourceAction, Option<&String>, RawActionTarget)> = Vec::new();
        let mut keys = BTreeSet::new();
        for action in &self.actions {
            match &action.dispatch {
                ActionDispatch::Procedure(procedure) => {
                    let granted = judge
                        .procedure(procedure, action.scope, &records, bulk)
                        .await?;
                    self.record_grants(&mut keys, &mut allowed, action, granted);
                }
                ActionDispatch::Operation(_) => {
                    collect_operation_checks(action, &records, bulk, &mut op_checks);
                }
                ActionDispatch::HostContract => {}
            }
        }
        let op_decisions = authorize_bounded(op_checks.iter().map(|(action, record, target)| {
            let backend = action.backend().expect("operation backend");
            let is_row = record.is_some();
            backend
                .authorize(viewer, target)
                .map(move |d| if is_row { settle_row(d, false) } else { d })
        }))
        .await?;
        for ((action, record, _), granted) in op_checks.into_iter().zip(op_decisions) {
            if granted {
                self.record_single_grant(
                    &mut keys,
                    &mut allowed,
                    action,
                    record.map(String::as_str),
                );
            }
        }
        self.finish_refresh(viewer, keys, allowed, records, bulk);
        Ok(())
    }

    /// 脱离 `ResourceContract` 的独立事件派发（支持 `OperationAction` 与 `procedure` 的行/批量/页头动作及两步预览）。
    pub async fn dispatch_standalone(
        &mut self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
        selection: Option<&[String]>,
    ) -> Option<bool> {
        let ComponentOperation::Call { params, .. } = &event.operation else {
            return None;
        };
        let (idx, phase) = self.match_action_call(&event.target)?;
        let action = self.actions[idx].clone();
        if phase == CallPhase::PreviewBack {
            self.handle_preview_back(&action, params, ctx);
            return Some(false);
        }
        let modal_key = self.modal_key(&action, params);
        let result = self
            .run_standalone_phase(&action, phase, params, ctx, selection)
            .await;
        match result {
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
                ctx.notify("success", completed);
                Some(true)
            }
            Ok((_, _)) => Some(false),
            Err(error) => {
                if let Some(key) = modal_key {
                    super::apply_action_call_error(&action, &key, &error, ctx, true);
                } else {
                    notify_error(ctx, &error);
                }
                Some(false)
            }
        }
    }

    async fn run_standalone_phase(
        &mut self,
        action: &ResourceAction,
        phase: CallPhase,
        params: &[Value],
        ctx: &mut EventCtx<'_>,
        selection: Option<&[String]>,
    ) -> Result<(ActionOutcome, Option<String>), ResourceError> {
        let (target, key, selected) = self.raw_target(action, params, selection)?;
        let raw_id = (action.scope == ActionScope::Record)
            .then(|| params.first().and_then(Value::as_str))
            .flatten();
        if phase == CallPhase::Execute && action.has_preview() {
            let Some(pending) = self.previews.get(&key).cloned() else {
                return Err(Self::denied());
            };
            if pending.target != target {
                self.previews.remove(&key);
                ctx.write_field(modal_field(&key, "$confirm"), Value::Null);
                return Err(Self::denied());
            }
            if let ActionDispatch::Operation(backend) = &action.dispatch {
                let req = RawOperationRequest {
                    viewer: ctx.viewer().clone(),
                    target: target.clone(),
                    data: pending.data.clone(),
                    idempotency_key: None,
                    confirm_token: pending.confirm_token.clone(),
                };
                if !backend.authorize_submission(&req).await? {
                    return Err(Self::denied());
                }
            } else {
                self.authorize_standalone(action, &target, ctx).await?;
            }
            let result = self
                .execute_standalone_prepared(
                    action,
                    &target,
                    &key,
                    pending.data,
                    pending.success_message,
                    pending.confirm_token,
                    ctx,
                )
                .await?;
            if result.0 == ActionOutcome::Succeeded {
                self.previews.remove(&key);
                ctx.write_field(modal_field(&key, "$confirm"), Value::Null);
            }
            return Ok(result);
        }
        if let (ActionScope::Record, RawActionTarget::Bulk(ids)) = (action.scope, &target) {
            return self
                .run_standalone_each(action, ids, &key, selection, ctx)
                .await;
        }
        if !matches!(action.dispatch, ActionDispatch::Operation(_)) {
            self.authorize_standalone(action, &target, ctx).await?;
        }
        let Some(prepared) = self.prepare_submit(action, &key, raw_id, selection, selected, ctx)?
        else {
            return Ok((ActionOutcome::NoReload, None));
        };
        if let ActionDispatch::Operation(backend) = &action.dispatch {
            let req = RawOperationRequest {
                viewer: ctx.viewer().clone(),
                target: target.clone(),
                data: prepared.data.clone(),
                idempotency_key: None,
                confirm_token: None,
            };
            if !backend.authorize_submission(&req).await? {
                return Err(Self::denied());
            }
            if phase == CallPhase::Preview
                && let Some(preview) = backend.preview(&req).await?
            {
                self.previews.insert(
                    key.clone(),
                    PendingActionPreview {
                        target: target.clone(),
                        data: prepared.data,
                        success_message: prepared.success_message,
                        confirm_token: preview.confirm_token.clone(),
                    },
                );
                ctx.write_field(modal_field(&key, "$confirm"), preview.to_confirm_json());
                return Ok((ActionOutcome::NoReload, None));
            }
        }
        self.execute_standalone_prepared(
            action,
            &target,
            &key,
            prepared.data,
            prepared.success_message,
            None,
            ctx,
        )
        .await
    }

    pub(super) async fn authorize_standalone(
        &self,
        action: &ResourceAction,
        target: &RawActionTarget,
        ctx: &EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        match &action.dispatch {
            ActionDispatch::Operation(backend) => backend
                .authorize(ctx.viewer(), target)
                .await?
                .then_some(())
                .ok_or_else(Self::denied),
            ActionDispatch::Procedure(_) => {
                let grants = self.allowed.get(&action.name).ok_or_else(denied)?;
                match target {
                    RawActionTarget::Page => grants.contains(&None),
                    RawActionTarget::Record(id) => grants.contains(&Some(id.clone())),
                    RawActionTarget::Bulk(ids) => {
                        ids.iter().all(|id| grants.contains(&Some(id.clone())))
                    }
                }
                .then_some(())
                .ok_or_else(denied)
            }
            ActionDispatch::HostContract => Err(Self::denied()),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_standalone_prepared(
        &self,
        action: &ResourceAction,
        target: &RawActionTarget,
        key: &str,
        data: Value,
        success_message: String,
        confirm_token: Option<String>,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(ActionOutcome, Option<String>), ResourceError> {
        match &action.dispatch {
            ActionDispatch::Operation(backend) => {
                let req = RawOperationRequest {
                    viewer: ctx.viewer().clone(),
                    target: target.clone(),
                    data,
                    idempotency_key: None,
                    confirm_token,
                };
                let called = backend.execute(&req).await;
                Ok((
                    Self::call_outcome(action, key, called, ctx),
                    Some(success_message),
                ))
            }
            ActionDispatch::Procedure(proc_name) => {
                let typed = match target {
                    RawActionTarget::Page => ActionTarget::Page,
                    RawActionTarget::Record(id) => ActionTarget::Record(id.clone()),
                    RawActionTarget::Bulk(ids) => ActionTarget::Bulk(ids.clone()),
                };
                let input = procedure::input(data, &typed);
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
                        Ok((ActionOutcome::Succeeded, Some(success_message)))
                    }
                    Ok(_) => Ok((ActionOutcome::Succeeded, Some(success_message))),
                    Err(error) => Ok((Self::call_outcome(action, key, Err(error), ctx), None)),
                }
            }
            ActionDispatch::HostContract => Err(Self::denied()),
        }
    }
}
