use super::bulk::{format_bulk_report, BulkReport};
use super::procedure::{self, denied};
use super::{ActionScope, ActionState, ActionTarget, ResourceAction};
use crate::fly::panel::PanelDefaults;
use crate::fly::resource::access::authorize_bounded;
use crate::fly::resource::feedback::{add_field_errors, notify_error};
use crate::fly::{ResourceContract, ResourceError, ResourceErrorKind};
use crate::sdui::table::MAX_PER_PAGE;
use crate::sdui::{modal_field, modal_scope, ComponentEvent, ComponentOperation, EventCtx};
use serde_json::Value;
use std::collections::BTreeSet;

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
        let action = self
            .actions
            .iter()
            .find(|action| event.target == action.method())?;
        let outcome = match self.execute(resource, action, params, ctx, selection).await {
            Ok(ActionOutcome::Succeeded) => {
                let completed = action.success_text(&ctx);
                ctx.notify("success", completed);
                ActionOutcome::Succeeded
            }
            Ok(outcome) => outcome,
            Err(error) => {
                notify_error(ctx, &error);
                let ids = params
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .chain(selection.into_iter().flatten().cloned());
                crate::fly::resource::denied::report::<R>(&error, &action.name, ids).await;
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
    ) -> Result<ActionOutcome, ResourceError> {
        let (target, key) = self.target::<R>(action, params, selection)?;
        if let Some(procedure) = action.procedure {
            return self
                .run_procedure(action, procedure, &target, &key, ctx)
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
        let Some(form) = self.forms.get(&key) else {
            return Err(Self::denied());
        };
        let validator = action.submit_validator();
        let dehydrator = action.submit_dehydrator();
        let Some(mut data) = form.submit(&validator, &dehydrator, ctx) else {
            return Ok(ActionOutcome::NoReload);
        };
        PanelDefaults::current().normalize_json_text(&mut data);
        let called = resource
            .run_action(ctx.viewer(), &action.name, &target, &data)
            .await;
        Ok(Self::call_outcome(action, &key, called, ctx))
    }

    /// 放行按 `refresh` 时 procedure 的 `admit` 结果先核对一遍，调用时服务端再走完整流水线。
    async fn run_procedure<I: std::fmt::Display>(
        &self,
        action: &ResourceAction,
        procedure: &'static str,
        target: &ActionTarget<I>,
        key: &str,
        ctx: &mut EventCtx<'_>,
    ) -> Result<ActionOutcome, ResourceError> {
        let grants = self.allowed.get(&action.name).ok_or_else(denied)?;
        let granted = match target {
            ActionTarget::Page => grants.contains(&None),
            ActionTarget::Record(id) => grants.contains(&Some(id.to_string())),
            ActionTarget::Bulk(ids) => ids.iter().all(|id| grants.contains(&Some(id.to_string()))),
        };
        let form = self.forms.get(key).filter(|_| granted).ok_or_else(denied)?;
        let validator = action.submit_validator();
        let dehydrator = action.submit_dehydrator();
        let Some(mut data) = form.submit(&validator, &dehydrator, ctx) else {
            return Ok(ActionOutcome::NoReload);
        };
        PanelDefaults::current().normalize_json_text(&mut data);
        let input = procedure::input(data, target);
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
                    return Ok(ActionOutcome::BulkCallFailed);
                }
                Ok(ActionOutcome::Succeeded)
            }
            Ok(_) => Ok(ActionOutcome::Succeeded),
            Err(error) => Ok(Self::call_outcome(action, key, Err(error), ctx)),
        }
    }

    fn call_outcome(
        action: &ResourceAction,
        key: &str,
        called: Result<(), ResourceError>,
        ctx: &mut EventCtx<'_>,
    ) -> ActionOutcome {
        let Err(error) = called else {
            return ActionOutcome::Succeeded;
        };
        let (scope, in_modal) = (action.scope, action.modal_shows(&error));
        if scope == ActionScope::Bulk {
            if let Some(report) = error.bulk_report() {
                let message = format_bulk_report(report, Some(&error), ctx);
                ctx.add_error(modal_scope(key), message.clone());
                ctx.notify(error.level(), message);
                return ActionOutcome::BulkCallFailed;
            }
        }
        let message = error.localized_message(&ctx);
        match error.field() {
            Some(field) => add_field_errors(
                ctx,
                &error,
                |name: &str| modal_field(key, name),
                field,
                message,
            ),
            None => ctx.add_error(modal_scope(key), message),
        }
        // 批量动作失败后列表会重载，弹框里的错误留不住，仍要通知。
        if scope == ActionScope::Bulk || !in_modal {
            notify_error(ctx, &error);
        }
        match scope {
            ActionScope::Bulk => ActionOutcome::BulkCallFailed,
            _ => ActionOutcome::NoReload,
        }
    }

    fn target<R: ResourceContract>(
        &self,
        action: &ResourceAction,
        params: &[Value],
        selection: Option<&[String]>,
    ) -> Result<(ActionTarget<R::Id>, String), ResourceError> {
        match (action.scope, params, selection) {
            (ActionScope::Page, [], _) => Ok((ActionTarget::Page, action.key(None))),
            (ActionScope::Record, [Value::String(raw)], _) => {
                let id = self.record_id::<R>(raw)?;
                Ok((ActionTarget::Record(id), action.key(Some(raw))))
            }
            // 批量按钮只表达对当前选中执行，不带 key：渲染时的选中集合可能已被同一次渲染上的勾选改过。
            (ActionScope::Bulk, [], Some(selection)) if self.bulk => {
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
                Ok((ActionTarget::Bulk(ids), action.key(None)))
            }
            _ => Err(Self::denied()),
        }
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
    fn denied() -> ResourceError {
        ResourceError::builtin(ResourceErrorKind::Denied, "fly-action-denied")
    }
}
