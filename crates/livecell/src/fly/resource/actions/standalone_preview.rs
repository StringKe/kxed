//! 独立表格动作的两步预览与确认执行阶段。

use super::backend::{ActionDispatch, RawActionTarget, RawOperationRequest};
use super::execute::ActionOutcome;
use super::state::PendingActionPreview;
use super::submit::PreparedSubmit;
use super::{ActionScope, ActionState, ResourceAction};
use crate::fly::ResourceError;
use crate::sdui::{EventCtx, modal_field};
use serde_json::Value;
use std::collections::BTreeMap;

impl ActionState {
    pub(super) async fn run_standalone_preview(
        &mut self,
        action: &ResourceAction,
        params: &[Value],
        ctx: &mut EventCtx<'_>,
        selection: Option<&[String]>,
    ) -> Result<(ActionOutcome, Option<String>), ResourceError> {
        let (target, key, selected) = self.raw_target(action, params, selection)?;
        if let (ActionScope::Record, RawActionTarget::Bulk(ids)) = (action.scope, &target) {
            return self
                .preview_standalone_each(action, ids, &key, selection, ctx)
                .await;
        }
        let ActionDispatch::Operation(backend) = &action.dispatch else {
            return Err(Self::denied());
        };
        let raw_id = (action.scope == ActionScope::Record)
            .then(|| params.first().and_then(Value::as_str))
            .flatten();
        let Some(prepared) = self.prepare_submit(action, &key, raw_id, selection, selected, ctx)?
        else {
            return Ok((ActionOutcome::NoReload, None));
        };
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
        let preview = backend
            .preview(&req)
            .await?
            .unwrap_or_else(|| super::each_preview::fallback_preview_for_raw_target(&target, ctx));
        self.previews.insert(
            key.clone(),
            PendingActionPreview {
                target,
                data: prepared.data,
                success_message: prepared.success_message,
                confirm_token: preview.confirm_token.clone(),
                confirm_tokens: BTreeMap::new(),
            },
        );
        ctx.write_field(modal_field(&key, "$confirm"), preview.to_confirm_json());
        Ok((ActionOutcome::NoReload, None))
    }

    pub(super) async fn run_standalone_confirmed(
        &mut self,
        action: &ResourceAction,
        params: &[Value],
        ctx: &mut EventCtx<'_>,
        selection: Option<&[String]>,
    ) -> Result<(ActionOutcome, Option<String>), ResourceError> {
        let (target, key, _) = self.raw_target(action, params, selection)?;
        let Some(pending) = self.previews.get(&key).cloned() else {
            return Err(Self::denied());
        };
        if pending.target != target {
            self.previews.remove(&key);
            ctx.write_field(modal_field(&key, "$confirm"), Value::Null);
            return Err(Self::denied());
        }
        if let (ActionScope::Record, RawActionTarget::Bulk(ids)) = (action.scope, &target) {
            if !matches!(action.dispatch, ActionDispatch::Operation(_)) {
                for id in ids {
                    self.authorize_standalone(action, &RawActionTarget::Record(id.clone()), ctx)
                        .await?;
                }
            }
            let prepared = PreparedSubmit {
                data: pending.data,
                success_message: pending.success_message,
            };
            let result = self
                .run_standalone_each_prepared(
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
        Ok(result)
    }
}
