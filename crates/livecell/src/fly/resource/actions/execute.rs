use super::bulk::{format_bulk_report, BulkReport};
use super::procedure::{self, denied};
use super::{ActionScope, ActionState, ActionTarget, ResourceAction};
use crate::fly::resource::access::authorize_bounded;
use crate::fly::resource::feedback::notify_error;
use crate::fly::{ResourceContract, ResourceError, ResourceErrorKind};
use crate::sdui::actions::modal_open_field;
use crate::sdui::table::MAX_PER_PAGE;
use crate::sdui::{modal_scope, ComponentEvent, ComponentOperation, EventCtx, FormState};
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(PartialEq, Eq)]
pub(crate) enum ActionOutcome {
    Succeeded,
    NoReload,
    BulkCallFailed,
}

type TargetResolution<I> = (ActionTarget<I>, String, Option<String>);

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

    fn modal_key(&self, action: &ResourceAction, params: &[Value]) -> Option<String> {
        action.effective_modal().map(|_| {
            let record = params
                .first()
                .and_then(Value::as_str)
                .filter(|_| action.scope == ActionScope::Record);
            self.action_key(&action.name, record)
        })
    }

    fn called_action(&self, event: &ComponentEvent) -> Option<&ResourceAction> {
        self.actions
            .iter()
            .find(|action| event.target == self.method_for(&action.name))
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
        if error.is_retryable() {
            if let Some(key) = self
                .called_action(event)
                .and_then(|action| self.modal_key(action, params))
            {
                ctx.add_error(modal_scope(&key), error.localized_message(&ctx));
            }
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
        let action = self.called_action(event)?;
        let modal_key = self.modal_key(action, params);
        let outcome = match self.execute(resource, action, params, ctx, selection).await {
            Ok((ActionOutcome::Succeeded, message)) => {
                let completed = message.unwrap_or_else(|| action.success_text(&ctx));
                if let Some(key) = modal_key {
                    let scope = modal_scope(&key);
                    if let Some(form) = self.forms.get_mut(&key) {
                        *form = FormState::scoped(scope.clone());
                    }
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
                    super::apply_action_call_error(action, &key, &error, ctx, true);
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
        if let Some(procedure) = action.procedure {
            return self
                .run_procedure(
                    action, procedure, &target, &key, raw_id, selection, selected, ctx,
                )
                .await;
        }
        let ids: Vec<Option<&R::Id>> = match &target {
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
        let Some(prepared) = self.prepare_submit(action, &key, raw_id, selection, selected, ctx)?
        else {
            let target_ids: Vec<String> = match &target {
                ActionTarget::Page => Vec::new(),
                ActionTarget::Record(id) => vec![id.to_string()],
                ActionTarget::Bulk(ids) => ids.iter().map(ToString::to_string).collect(),
            };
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
        let called = resource
            .run_action(ctx.viewer(), &action.name, &target, &prepared.data)
            .await;
        if called.is_ok() {
            let target_ids: Vec<String> = match &target {
                ActionTarget::Page => Vec::new(),
                ActionTarget::Record(id) => vec![id.to_string()],
                ActionTarget::Bulk(ids) => ids.iter().map(ToString::to_string).collect(),
            };
            crate::fly::resource::audit::record_mutation::<R>(
                ctx.viewer(),
                &action.name,
                target_ids,
                &prepared.data,
            )
            .await;
        }
        let outcome = Self::call_outcome(action, &key, called, ctx);
        Ok((outcome, Some(prepared.success_message)))
    }

    /// 放行按 `refresh` 时 procedure 的 `admit` 结果先核对一遍，调用时服务端再走完整流水线。
    #[allow(clippy::too_many_arguments)]
    async fn run_procedure<I: std::fmt::Display>(
        &self,
        action: &ResourceAction,
        procedure: &'static str,
        target: &ActionTarget<I>,
        key: &str,
        raw_id: Option<&str>,
        selection: Option<&[String]>,
        selected: Option<String>,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(ActionOutcome, Option<String>), ResourceError> {
        let grants = self.allowed.get(&action.name).ok_or_else(denied)?;
        let granted = match target {
            ActionTarget::Page => grants.contains(&None),
            ActionTarget::Record(id) => grants.contains(&Some(id.to_string())),
            ActionTarget::Bulk(ids) => ids.iter().all(|id| grants.contains(&Some(id.to_string()))),
        };
        if !granted {
            return Err(denied());
        }
        let Some(prepared) = self.prepare_submit(action, key, raw_id, selection, selected, ctx)?
        else {
            return Ok((ActionOutcome::NoReload, None));
        };
        let input = procedure::input(prepared.data, target);
        let procedures = ctx.procedures().map_err(|_| procedure::missing_runner())?;
        let called = procedures
            .call(procedure, input)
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

    fn target<R: ResourceContract>(
        &self,
        action: &ResourceAction,
        params: &[Value],
        selection: Option<&[String]>,
    ) -> Result<TargetResolution<R::Id>, ResourceError> {
        match (action.scope, params, selection) {
            (ActionScope::Page, [], _) => Ok((
                ActionTarget::Page,
                self.action_key(&action.name, None),
                None,
            )),
            (ActionScope::Record, [Value::String(raw)], _) => {
                let id = self.record_id::<R>(raw)?;
                Ok((
                    ActionTarget::Record(id),
                    self.action_key(&action.name, Some(raw)),
                    None,
                ))
            }
            (ActionScope::Record, [Value::String(raw), _], _) if action.toggle.is_some() => {
                let id = self.record_id::<R>(raw)?;
                Ok((
                    ActionTarget::Record(id),
                    self.action_key(&action.name, Some(raw)),
                    None,
                ))
            }
            (ActionScope::Record, [Value::String(raw), Value::String(selected)], _)
                if action.value_field.is_some() || action.effective_modal().is_none() =>
            {
                let id = self.record_id::<R>(raw)?;
                Ok((
                    ActionTarget::Record(id),
                    self.action_key(&action.name, Some(raw)),
                    Some(selected.clone()),
                ))
            }
            // 批量按钮只表达对当前选中执行，不带 key：渲染时的选中集合可能已被同一次渲染上的勾选改过。
            (ActionScope::Bulk, [], Some(selection)) if self.bulk => Ok((
                ActionTarget::Bulk(self.selected_ids::<R>(selection)?),
                self.action_key(&action.name, None),
                None,
            )),
            (ActionScope::Record, [], Some(selection)) if self.bulk && action.also_bulk => Ok((
                ActionTarget::Bulk(self.selected_ids::<R>(selection)?),
                self.action_key(&action.name, None),
                None,
            )),
            _ => Err(Self::denied()),
        }
    }

    fn selected_ids<R: ResourceContract>(
        &self,
        selection: &[String],
    ) -> Result<Vec<R::Id>, ResourceError> {
        if selection.is_empty() {
            return Err(ResourceError::builtin(
                ResourceErrorKind::Invalid,
                "fly-bulk-reselect",
            ));
        }
        if selection.len() > MAX_PER_PAGE as usize {
            return Err(Self::denied());
        }
        let mut seen = BTreeSet::new();
        let mut ids = Vec::with_capacity(selection.len());
        for raw in selection {
            if !seen.insert(raw) {
                return Err(Self::denied());
            }
            ids.push(self.record_id::<R>(raw)?);
        }
        Ok(ids)
    }

    fn record_id<R: ResourceContract>(&self, raw: &str) -> Result<R::Id, ResourceError> {
        if !self.records.contains(raw) {
            return Err(Self::denied());
        }
        let id = raw.parse::<R::Id>().map_err(|_| Self::denied())?;
        if id.to_string() != raw {
            return Err(Self::denied());
        }
        Ok(id)
    }

    /// 带 Fly 目录条目，通知时按事件的 page locale 显示。
    pub(super) fn denied() -> ResourceError {
        ResourceError::builtin(ResourceErrorKind::Denied, "fly-action-denied")
    }
}
