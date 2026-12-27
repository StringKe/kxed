//! `also_bulk` 的 Record 动作在批量栏上的只读预览与多行摘要聚合。

use super::backend::{ActionDispatch, RawActionTarget, RawOperationRequest};
use super::execute::ActionOutcome;
use super::state::PendingActionPreview;
use super::{ActionState, ActionTarget, ResourceAction};
use crate::fly::resource::OperationPreview;
use crate::fly::{ResourceContract, ResourceError};
use crate::sdui::{Color, EventCtx, modal_field};
use serde_json::Value;
use std::collections::BTreeMap;

fn color_rank(color: Color) -> u8 {
    match color {
        Color::Danger => 5,
        Color::Warning => 4,
        Color::Info => 3,
        Color::Success => 2,
        Color::Primary => 1,
        Color::Gray => 0,
        _ => 1,
    }
}

pub(super) fn merge_each_previews(
    previews: Vec<(String, OperationPreview)>,
) -> (OperationPreview, BTreeMap<String, String>) {
    let mut tokens = BTreeMap::new();
    for (id, preview) in &previews {
        if let Some(token) = &preview.confirm_token {
            tokens.insert(id.clone(), token.clone());
        }
    }
    if previews.len() == 1 {
        let (_, single) = previews.into_iter().next().unwrap();
        return (single, tokens);
    }
    let total = previews.len();
    let has_explicit_count = previews.iter().any(|(_, p)| p.affected_count.is_some());
    let affected_count = if has_explicit_count {
        previews
            .iter()
            .map(|(_, p)| p.affected_count.unwrap_or(1))
            .sum()
    } else {
        total
    };
    let title = previews.iter().find_map(|(_, p)| p.title.clone());
    let confirm_label = previews.iter().find_map(|(_, p)| p.confirm_label.clone());
    let color = previews
        .iter()
        .filter_map(|(_, p)| p.color)
        .max_by_key(|c| color_rank(*c));
    let first_summary = previews
        .first()
        .map(|(_, p)| p.summary.clone())
        .unwrap_or_default();
    let all_same_summary = previews.iter().all(|(_, p)| p.summary == first_summary);
    let mut details = Vec::new();
    for (_, preview) in previews {
        if !all_same_summary && preview.details.is_empty() && !preview.summary.is_empty() {
            details.push(preview.summary);
        }
        details.extend(preview.details);
    }
    let merged = OperationPreview {
        title,
        summary: first_summary,
        affected_count: Some(affected_count),
        details,
        color,
        confirm_label,
        confirm_token: None,
    };
    (merged, tokens)
}

impl ActionState {
    pub(super) async fn preview_each<R: ResourceContract>(
        &mut self,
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
        let mut previews = Vec::new();
        match &action.dispatch {
            ActionDispatch::Operation(backend) => {
                self.authorize_each_operation_submission(
                    backend,
                    ids.iter().map(ToString::to_string),
                    &prepared.data,
                    &BTreeMap::new(),
                    ctx,
                )
                .await?;
                for id in ids {
                    let raw_id = id.to_string();
                    let req = RawOperationRequest {
                        viewer: ctx.viewer().clone(),
                        target: RawActionTarget::Record(raw_id.clone()),
                        data: prepared.data.clone(),
                        idempotency_key: None,
                        confirm_token: None,
                    };
                    if let Some(preview) = backend.preview(&req).await? {
                        previews.push((raw_id, preview));
                    }
                }
            }
            ActionDispatch::HostContract | ActionDispatch::Procedure(_) => {
                for id in ids {
                    let target = ActionTarget::Record(id.clone());
                    if let Some(preview) = resource
                        .preview_action(ctx.viewer(), &action.name, &target, &prepared.data)
                        .await?
                    {
                        previews.push((id.to_string(), preview));
                    }
                }
            }
        }
        if !previews.is_empty() {
            let (merged, confirm_tokens) = merge_each_previews(previews);
            let confirm_token = merged.confirm_token.clone();
            let confirm_json = merged.to_confirm_json();
            self.previews.insert(
                key.to_owned(),
                PendingActionPreview {
                    target: RawActionTarget::Bulk(ids.iter().map(ToString::to_string).collect()),
                    data: prepared.data,
                    success_message: prepared.success_message,
                    confirm_token,
                    confirm_tokens,
                },
            );
            ctx.write_field(modal_field(key, "$confirm"), confirm_json);
            return Ok((ActionOutcome::NoReload, None));
        }
        if matches!(action.dispatch, ActionDispatch::Operation(_)) {
            return Err(Self::denied());
        }
        self.previews.remove(key);
        ctx.write_field(modal_field(key, "$confirm"), Value::Null);
        self.run_each_prepared(resource, action, ids, key, prepared, &BTreeMap::new(), ctx)
            .await
    }

    pub(super) async fn preview_standalone_each(
        &mut self,
        action: &ResourceAction,
        ids: &[String],
        key: &str,
        selection: Option<&[String]>,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(ActionOutcome, Option<String>), ResourceError> {
        let ActionDispatch::Operation(backend) = &action.dispatch else {
            return Err(Self::denied());
        };
        let Some(prepared) = self.prepare_submit(action, key, None, selection, None, ctx)? else {
            return Ok((ActionOutcome::NoReload, None));
        };
        self.authorize_each_operation_submission(
            backend,
            ids.iter().cloned(),
            &prepared.data,
            &BTreeMap::new(),
            ctx,
        )
        .await?;
        let mut previews = Vec::new();
        for id in ids {
            let req = RawOperationRequest {
                viewer: ctx.viewer().clone(),
                target: RawActionTarget::Record(id.clone()),
                data: prepared.data.clone(),
                idempotency_key: None,
                confirm_token: None,
            };
            if let Some(preview) = backend.preview(&req).await? {
                previews.push((id.clone(), preview));
            }
        }
        if previews.is_empty() {
            return Err(Self::denied());
        }
        let (merged, confirm_tokens) = merge_each_previews(previews);
        let confirm_token = merged.confirm_token.clone();
        let confirm_json = merged.to_confirm_json();
        self.previews.insert(
            key.to_owned(),
            PendingActionPreview {
                target: RawActionTarget::Bulk(ids.to_vec()),
                data: prepared.data,
                success_message: prepared.success_message,
                confirm_token,
                confirm_tokens,
            },
        );
        ctx.write_field(modal_field(key, "$confirm"), confirm_json);
        Ok((ActionOutcome::NoReload, None))
    }
}
