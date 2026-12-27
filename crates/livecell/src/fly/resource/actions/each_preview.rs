//! `also_bulk` 的 Record 动作在批量栏上的只读预览与多行摘要聚合。

use super::backend::{ActionDispatch, RawActionTarget, RawOperationRequest};
use super::execute::ActionOutcome;
use super::state::PendingActionPreview;
use super::{ActionState, ActionTarget, ResourceAction};
use crate::fly::i18n;
use crate::fly::resource::OperationPreview;
use crate::fly::{ResourceContract, ResourceError};
use crate::sdui::{Color, EventCtx, MessageArg, PageLanguage, modal_field};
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

fn count_arg(count: usize) -> MessageArg {
    MessageArg::from(i64::try_from(count).unwrap_or_default())
}

fn target_summary_line(page: &impl PageLanguage, id: &str, summary: &str) -> String {
    i18n::text(
        page,
        "fly-preview-target-summary",
        &[
            ("id", MessageArg::from(id)),
            ("summary", MessageArg::from(summary)),
        ],
    )
}

fn target_no_details_line(page: &impl PageLanguage, id: &str) -> String {
    i18n::text(
        page,
        "fly-preview-target-no-details",
        &[("id", MessageArg::from(id))],
    )
}

fn push_target_details(
    details: &mut Vec<String>,
    id: &str,
    summary: &str,
    existing: Vec<String>,
    page: &impl PageLanguage,
) {
    if !summary.is_empty() {
        details.push(target_summary_line(page, id, summary));
        details.extend(existing);
    } else if let Some((first, rest)) = existing.split_first() {
        details.push(target_summary_line(page, id, first));
        details.extend(rest.iter().cloned());
    } else {
        details.push(target_no_details_line(page, id));
    }
}

pub(crate) fn fallback_page_preview(page: &impl PageLanguage) -> OperationPreview {
    OperationPreview::new(i18n::text(page, "fly-preview-none-page", &[]))
}

pub(super) fn fallback_preview_for_raw_target(
    target: &RawActionTarget,
    page: &impl PageLanguage,
) -> OperationPreview {
    match target {
        RawActionTarget::Page => fallback_page_preview(page),
        RawActionTarget::Record(id) => OperationPreview::new(i18n::text(
            page,
            "fly-preview-none-record",
            &[("id", MessageArg::from(id.as_str()))],
        ))
        .affected_count(1)
        .detail(target_no_details_line(page, id)),
        RawActionTarget::Bulk(ids) => {
            let mut preview = OperationPreview::new(i18n::text(
                page,
                "fly-preview-bulk-no-details",
                &[("count", count_arg(ids.len()))],
            ))
            .affected_count(ids.len());
            for id in ids {
                preview = preview.detail(target_no_details_line(page, id));
            }
            preview
        }
    }
}

pub(super) fn finalize_preview_for_raw_target(
    preview: Option<OperationPreview>,
    target: &RawActionTarget,
    page: &impl PageLanguage,
) -> OperationPreview {
    let Some(mut preview) = preview else {
        return fallback_preview_for_raw_target(target, page);
    };
    match target {
        RawActionTarget::Page => preview,
        RawActionTarget::Record(id) => {
            preview.affected_count.get_or_insert(1);
            let mut details = Vec::with_capacity(preview.details.len() + 1);
            let existing = std::mem::take(&mut preview.details);
            push_target_details(&mut details, id, &preview.summary, existing, page);
            preview.details = details;
            preview
        }
        RawActionTarget::Bulk(ids) => {
            preview.affected_count.get_or_insert(ids.len());
            let mut details = Vec::with_capacity(ids.len() + preview.details.len());
            for id in ids {
                details.push(if preview.summary.is_empty() {
                    target_no_details_line(page, id)
                } else {
                    target_summary_line(page, id, &preview.summary)
                });
            }
            details.extend(preview.details);
            preview.details = details;
            preview
        }
    }
}

pub(super) fn merge_each_previews(
    entries: Vec<(String, Option<OperationPreview>)>,
    page: &impl PageLanguage,
) -> (OperationPreview, BTreeMap<String, String>) {
    let mut tokens = BTreeMap::new();
    for (id, preview) in &entries {
        if let Some(token) = preview.as_ref().and_then(|p| p.confirm_token.as_ref()) {
            tokens.insert(id.clone(), token.clone());
        }
    }
    if entries.len() == 1 {
        let (id, single) = entries.into_iter().next().unwrap();
        let preview = finalize_preview_for_raw_target(single, &RawActionTarget::Record(id), page);
        return (preview, tokens);
    }
    let total = entries.len();
    let missing_count = entries.iter().filter(|(_, p)| p.is_none()).count();
    let affected_count = entries
        .iter()
        .map(|(_, p)| p.as_ref().and_then(|p| p.affected_count).unwrap_or(1))
        .sum();
    let title = entries
        .iter()
        .find_map(|(_, p)| p.as_ref().and_then(|p| p.title.clone()));
    let confirm_label = entries
        .iter()
        .find_map(|(_, p)| p.as_ref().and_then(|p| p.confirm_label.clone()));
    let color = entries
        .iter()
        .filter_map(|(_, p)| p.as_ref().and_then(|p| p.color))
        .max_by_key(|c| color_rank(*c));
    let first_summary = entries
        .first()
        .and_then(|(_, p)| p.as_ref())
        .map(|p| p.summary.as_str())
        .unwrap_or_default();
    let all_same_nonempty_summary = missing_count == 0
        && !first_summary.is_empty()
        && entries
            .iter()
            .all(|(_, p)| p.as_ref().is_some_and(|p| p.summary == first_summary));

    let summary = if all_same_nonempty_summary {
        first_summary.to_owned()
    } else if missing_count == total {
        i18n::text(
            page,
            "fly-preview-bulk-no-details",
            &[("count", count_arg(total))],
        )
    } else if missing_count > 0 {
        i18n::text(
            page,
            "fly-preview-bulk-partial-no-details",
            &[
                ("count", count_arg(total)),
                ("missing", count_arg(missing_count)),
            ],
        )
    } else {
        i18n::text(
            page,
            "fly-preview-bulk-summary",
            &[("count", count_arg(total))],
        )
    };
    let mut details = Vec::with_capacity(total);
    for (id, preview) in entries {
        match preview {
            Some(p) => push_target_details(&mut details, &id, &p.summary, p.details, page),
            None => details.push(target_no_details_line(page, &id)),
        }
    }

    let merged = OperationPreview {
        title,
        summary,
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
        let mut entries = Vec::with_capacity(ids.len());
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
                    let preview = backend.preview(&req).await?;
                    entries.push((raw_id, preview));
                }
            }
            ActionDispatch::HostContract | ActionDispatch::Procedure(_) => {
                for id in ids {
                    let target = ActionTarget::Record(id.clone());
                    let preview = resource
                        .preview_action(ctx.viewer(), &action.name, &target, &prepared.data)
                        .await?;
                    entries.push((id.to_string(), preview));
                }
            }
        }
        let (merged, confirm_tokens) = merge_each_previews(entries, ctx);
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
        Ok((ActionOutcome::NoReload, None))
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
        let mut entries = Vec::with_capacity(ids.len());
        for id in ids {
            let req = RawOperationRequest {
                viewer: ctx.viewer().clone(),
                target: RawActionTarget::Record(id.clone()),
                data: prepared.data.clone(),
                idempotency_key: None,
                confirm_token: None,
            };
            let preview = backend.preview(&req).await?;
            entries.push((id.clone(), preview));
        }
        let (merged, confirm_tokens) = merge_each_previews(entries, ctx);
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
