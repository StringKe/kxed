//! `also_bulk` 的 Record 动作在批量栏上的执行：选中的每一行各走一次单行授权与执行，授权层不必另设批量动作名。

use super::bulk::{format_bulk_report, BulkItemFailure, BulkReport};
use super::execute::ActionOutcome;
use super::procedure::{self, denied};
use super::{ActionState, ActionTarget, ResourceAction};
use crate::fly::resource::access::authorize_bounded;
use crate::fly::{ResourceContract, ResourceError};
use crate::sdui::{modal_scope, EventCtx};

impl ActionState {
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
        let granted = match action.procedure {
            Some(_) => {
                let grants = self.allowed.get(&action.name).ok_or_else(denied)?;
                ids.iter().all(|id| grants.contains(&Some(id.to_string())))
            }
            None => !authorize_bounded(
                ids.iter()
                    .map(|id| resource.authorize_action(ctx.viewer(), &action.name, Some(id))),
            )
            .await?
            .contains(&false),
        };
        if !granted {
            return Err(Self::denied());
        }
        let Some(prepared) = self.prepare_submit(action, key, None, selection, None, ctx)? else {
            if action.procedure.is_none() {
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
        let (mut succeeded, mut failed) = (0, Vec::new());
        for id in ids {
            let target = ActionTarget::Record(id.clone());
            let called = match action.procedure {
                Some(name) => {
                    let procedures = ctx.procedures().map_err(|_| procedure::missing_runner())?;
                    let input = procedure::input(prepared.data.clone(), &target);
                    procedures
                        .call(name, input)
                        .await
                        .map(drop)
                        .map_err(ResourceError::from)
                }
                None => {
                    resource
                        .run_action(ctx.viewer(), &action.name, &target, &prepared.data)
                        .await
                }
            };
            match called {
                Ok(()) => {
                    succeeded += 1;
                    if action.procedure.is_none() {
                        crate::fly::resource::audit::record_mutation::<R>(
                            ctx.viewer(),
                            &action.name,
                            [id.to_string()],
                            &prepared.data,
                        )
                        .await;
                    }
                }
                Err(error) => failed.push(BulkItemFailure::new(
                    id.to_string(),
                    Some(error.localized_message(&ctx)),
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
