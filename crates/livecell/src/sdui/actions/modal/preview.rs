//! Modal 两步预览确认渲染辅助：检测 `$confirm.pending == true` 时渲染预览摘要卡片与两步按钮。

use super::Modal;
use crate::sdui::schema::{ClosureCtx, Color};
use crate::sdui::{RenderSink, RenderSsr};
use serde_json::Value;

pub(super) struct PreviewState {
    pub title: Option<String>,
    pub summary: String,
    pub affected_count: Option<usize>,
    pub details: Vec<String>,
    pub color: Option<Color>,
    pub confirm_label: Option<String>,
}

impl PreviewState {
    pub(super) fn from_scope(ctx: &ClosureCtx<'_>, scope: &str) -> Option<Self> {
        let confirm = ctx.for_page_scope(scope).get("$confirm")?;
        if confirm.get("pending").and_then(Value::as_bool) != Some(true) {
            return None;
        }
        let title = confirm
            .get("title")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let summary = confirm
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let affected_count = confirm
            .get("affected_count")
            .and_then(Value::as_u64)
            .map(|n| n as usize);
        let details = confirm
            .get("details")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let color = confirm
            .get("color")
            .and_then(Value::as_str)
            .and_then(parse_color);
        let confirm_label = confirm
            .get("confirm_label")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        Some(Self {
            title,
            summary,
            affected_count,
            details,
            color,
            confirm_label,
        })
    }

    pub(super) fn render_card(&self, ctx: &ClosureCtx<'_>, scope: &str, sink: &mut RenderSink<'_>) {
        let title = self.title.as_deref();
        let summary = self.summary.as_str();
        let count_text = self.affected_count.map(|count| format!("({count})"));
        let details = &self.details;
        let scope_error = ctx.validation_error(scope);
        let prefix = format!("{scope}.");
        let field_errors: Vec<(&str, &str)> = ctx
            .invalid_fields()
            .filter_map(|key| {
                let field = key.strip_prefix(&prefix)?;
                let message = ctx.validation_error(key)?;
                Some((field, message))
            })
            .collect();
        let has_errors = scope_error.is_some() || !field_errors.is_empty();
        crate::view! {
            <div class="kxed-modal-preview" data-kxed-preview-pending="true">
                @if has_errors {
                    <div class="kxed-modal-error" role="alert">
                        @if let Some(error) = scope_error {
                            <p>{error}</p>
                        }
                        @if !field_errors.is_empty() {
                            <ul class="kxed-modal-preview-errors">
                                @for (field, message) in &field_errors {
                                    <li>
                                        <span class="kxed-modal-preview-error-field">{*field}</span>
                                        {": "}
                                        {*message}
                                    </li>
                                }
                            </ul>
                        }
                    </div>
                }
                @if let Some(title) = title {
                    <h3 class="kxed-modal-preview-title">{title}</h3>
                }
                <p class="kxed-modal-preview-summary">
                    {summary}
                    @if let Some(ref count) = count_text {
                        <span class="kxed-modal-preview-count">{" "}{count.as_str()}</span>
                    }
                </p>
                @if !details.is_empty() {
                    <ul class="kxed-modal-preview-details">
                        @for item in details {
                            <li>{item.as_str()}</li>
                        }
                    </ul>
                }
            </div>
        }
        .render_to(sink);
    }

    pub(super) fn resolve_confirm_label(&self, modal: &Modal, ctx: &ClosureCtx<'_>) -> String {
        self.confirm_label
            .clone()
            .or_else(|| modal.preview_confirm_label.as_ref().map(|l| l.get(ctx)))
            .unwrap_or_else(|| modal.submit_label.get(ctx))
    }

    pub(super) fn resolve_confirm_color(
        &self,
        modal: &Modal,
        ctx: &ClosureCtx<'_>,
        trigger_color: Color,
    ) -> Color {
        self.color
            .unwrap_or_else(|| modal.resolve_color(ctx, trigger_color))
    }
}

pub(super) fn step1_submit_action(modal: &Modal, action: &str) -> String {
    if modal.preview {
        format!("{action}.preview")
    } else {
        action.to_owned()
    }
}

pub(super) fn step1_submit_label(modal: &Modal, ctx: &ClosureCtx<'_>) -> String {
    if modal.preview {
        if let Some(label) = &modal.preview_submit_label {
            return label.get(ctx);
        }
    }
    modal.submit_label.get(ctx)
}

pub(super) fn preview_back_action(action: &str) -> String {
    format!("{action}.preview_back")
}

fn parse_color(name: &str) -> Option<Color> {
    match name {
        "primary" => Some(Color::Primary),
        "gray" => Some(Color::Gray),
        "success" => Some(Color::Success),
        "warning" => Some(Color::Warning),
        "danger" => Some(Color::Danger),
        "info" => Some(Color::Info),
        _ => None,
    }
}
