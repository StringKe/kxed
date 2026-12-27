//! `also_bulk` 的 Record 动作在批量栏上的执行：选中的每一行各走一次单行授权与执行，授权层不必另设批量动作名。

use super::backend::{ActionDispatch, RawActionTarget, RawOperationRequest};
use super::bulk::{BulkItemFailure, BulkReport, format_bulk_report};
use super::execute::ActionOutcome;
use super::procedure::{self, denied};
use super::submit::PreparedSubmit;
use super::{ActionState, ActionTarget, ResourceAction};
use crate::fly::resource::access::authorize_bounded;
use crate::fly::{ResourceContract, ResourceError};
use crate::sdui::{EventCtx, modal_scope};
use serde_json::Value;
use std::collections::BTreeMap;

impl ActionState {
    pub(super) async fn authorize_each_non_operation<R: ResourceContract>(
        &self,
        resource: &R,
        action: &ResourceAction,
        ids: &[R::Id],
        ctx: &EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        if matches!(action.dispatch, ActionDispatch::Operation(_)) {
            return Ok(());
        }
        let granted = match &action.dispatch {
            ActionDispatch::Procedure(_) => {
                let grants = self.allowed.get(&action.name).ok_or_else(denied)?;
                ids.iter().all(|id| grants.contains(&Some(id.to_string())))
            }
            ActionDispatch::HostContract => !authorize_bounded(
                ids.iter()
                    .map(|id| resource.authorize_action(ctx.viewer(), &action.name, Some(id))),
            )
            .await?
            .contains(&false),
            ActionDispatch::Operation(_) => unreachable!(),
        };
        if !granted {
            return Err(Self::denied());
        }
        Ok(())
    }

    pub(super) async fn authorize_each_operation_submission(
        &self,
        backend: &std::sync::Arc<dyn super::ActionBackend>,
        ids: impl IntoIterator<Item = String>,
        data: &Value,
        confirm_tokens: &BTreeMap<String, String>,
        ctx: &EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        let viewer = ctx.viewer();
        let granted = !authorize_bounded(ids.into_iter().map(|id| {
            let confirm_token = confirm_tokens.get(&id).cloned();
            let req = RawOperationRequest {
                viewer: viewer.clone(),
                target: RawActionTarget::Record(id),
                data: data.clone(),
                idempotency_key: None,
                confirm_token,
            };
            async move { backend.authorize_submission(&req).await }
        }))
        .await?
        .contains(&false);
        if !granted {
            return Err(Self::denied());
        }
        Ok(())
    }

    /// 一行失败不拦后面的行，回执写明成功数与每条失败原因。
    pub(super) async fn run_each<R: ResourceContract>(
        &self,
        resource: &R,
        action: &ResourceAction,
        ids: &[R::Id],
        key: &str,
        selection: Option<&[String]>,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(ActionOutcome, Option<String>), ResourceError> {
        self.authorize_each_non_operation(resource, action, ids, ctx)
            .await?;
        let Some(prepared) = self.prepare_submit(action, key, None, selection, None, ctx)? else {
            if matches!(action.dispatch, ActionDispatch::HostContract) {
                crate::fly::resource::denied::rejected_on(
                    resource,
                    ctx.viewer(),
                    &action.name,
                    crate::SubmitRejectionKind::Validation,
                    ids.iter().map(ToString::to_string).collect::<Vec<_>>(),
                    ctx.error_fields(),
                )
                .await;
            }
            return Ok((ActionOutcome::NoReload, None));
        };
        self.run_each_prepared(resource, action, ids, key, prepared, &BTreeMap::new(), ctx)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_each_prepared<R: ResourceContract>(
        &self,
        resource: &R,
        action: &ResourceAction,
        ids: &[R::Id],
        key: &str,
        prepared: PreparedSubmit,
        confirm_tokens: &BTreeMap<String, String>,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(ActionOutcome, Option<String>), ResourceError> {
        if let ActionDispatch::Operation(backend) = &action.dispatch {
            self.authorize_each_operation_submission(
                backend,
                ids.iter().map(ToString::to_string),
                &prepared.data,
                confirm_tokens,
                ctx,
            )
            .await?;
        }
        let (mut succeeded_ids, mut failed) = (Vec::new(), Vec::new());
        for id in ids {
            let raw_id = id.to_string();
            let target = ActionTarget::Record(id.clone());
            let called = match &action.dispatch {
                ActionDispatch::Procedure(name) => {
                    let procedures = ctx.procedures().map_err(|_| procedure::missing_runner())?;
                    let input = procedure::input(prepared.data.clone(), &target);
                    procedures
                        .call(*name, input)
                        .await
                        .map(drop)
                        .map_err(ResourceError::from)
                }
                ActionDispatch::Operation(backend) => {
                    let req = RawOperationRequest {
                        viewer: ctx.viewer().clone(),
                        target: RawActionTarget::Record(raw_id.clone()),
                        data: prepared.data.clone(),
                        idempotency_key: None,
                        confirm_token: confirm_tokens.get(&raw_id).cloned(),
                    };
                    backend.execute(&req).await
                }
                ActionDispatch::HostContract => {
                    resource
                        .run_action(ctx.viewer(), &action.name, &target, &prepared.data)
                        .await
                }
            };
            match called {
                Ok(()) => succeeded_ids.push(raw_id),
                Err(error) => failed.push(BulkItemFailure::new(
                    raw_id,
                    Some(error.localized_message(&ctx)),
                )),
            }
        }
        let succeeded = succeeded_ids.len();
        let needs_resource_audit = match &action.dispatch {
            ActionDispatch::HostContract => true,
            ActionDispatch::Operation(backend) => !backend.has_audit(),
            ActionDispatch::Procedure(_) => false,
        };
        if !succeeded_ids.is_empty() && needs_resource_audit {
            crate::fly::resource::audit::record_mutation::<R>(
                ctx.viewer(),
                &action.name,
                succeeded_ids,
                &prepared.data,
            )
            .await;
        }
        if failed.is_empty() {
            return Ok((ActionOutcome::Succeeded, Some(prepared.success_message)));
        }
        let message = format_bulk_report(&BulkReport::partial(succeeded, failed, 0), None, ctx);
        ctx.add_error(modal_scope(key), message.clone());
        ctx.notify("warning", message);
        Ok((ActionOutcome::BulkCallFailed, None))
    }

    pub(super) async fn run_standalone_each(
        &self,
        action: &ResourceAction,
        ids: &[String],
        key: &str,
        selection: Option<&[String]>,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(ActionOutcome, Option<String>), ResourceError> {
        if !matches!(action.dispatch, ActionDispatch::Operation(_)) {
            for id in ids {
                self.authorize_standalone(action, &RawActionTarget::Record(id.clone()), ctx)
                    .await?;
            }
        }
        let Some(prepared) = self.prepare_submit(action, key, None, selection, None, ctx)? else {
            return Ok((ActionOutcome::NoReload, None));
        };
        self.run_standalone_each_prepared(action, ids, key, prepared, &BTreeMap::new(), ctx)
            .await
    }

    pub(super) async fn run_standalone_each_prepared(
        &self,
        action: &ResourceAction,
        ids: &[String],
        key: &str,
        prepared: PreparedSubmit,
        confirm_tokens: &BTreeMap<String, String>,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(ActionOutcome, Option<String>), ResourceError> {
        if let ActionDispatch::Operation(backend) = &action.dispatch {
            self.authorize_each_operation_submission(
                backend,
                ids.iter().cloned(),
                &prepared.data,
                confirm_tokens,
                ctx,
            )
            .await?;
        }
        let (mut succeeded, mut failed) = (0usize, Vec::new());
        for id in ids {
            let called = match &action.dispatch {
                ActionDispatch::Operation(backend) => {
                    let req = RawOperationRequest {
                        viewer: ctx.viewer().clone(),
                        target: RawActionTarget::Record(id.clone()),
                        data: prepared.data.clone(),
                        idempotency_key: None,
                        confirm_token: confirm_tokens.get(id).cloned(),
                    };
                    backend.execute(&req).await
                }
                ActionDispatch::Procedure(name) => {
                    let procs = ctx.procedures().map_err(|_| procedure::missing_runner())?;
                    let input =
                        procedure::input(prepared.data.clone(), &ActionTarget::Record(id.clone()));
                    procs
                        .call(*name, input)
                        .await
                        .map(drop)
                        .map_err(ResourceError::from)
                }
                ActionDispatch::HostContract => Err(Self::denied()),
            };
            match called {
                Ok(()) => succeeded += 1,
                Err(e) => failed.push(BulkItemFailure::new(
                    id.clone(),
                    Some(e.localized_message(&ctx)),
                )),
            }
        }
        if failed.is_empty() {
            return Ok((ActionOutcome::Succeeded, Some(prepared.success_message)));
        }
        let message = format_bulk_report(&BulkReport::partial(succeeded, failed, 0), None, ctx);
        ctx.add_error(modal_scope(key), message.clone());
        ctx.notify("warning", message);
        Ok((ActionOutcome::BulkCallFailed, None))
    }
}
