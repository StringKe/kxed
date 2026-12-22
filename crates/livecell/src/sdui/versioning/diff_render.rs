//! `DiffViewer` 的工具条、统计徽章与结构化字段差异表渲染。

use super::diff_line_render::render_line_diff;
use super::diff_viewer::DiffViewer;
use super::field_diff::{FieldDiff, FieldDiffKind, FieldDiffRow};
use super::line_diff::{DiffSummary, DiffViewMode};
use super::{diff_style, versioning_style, DIFF_VIEWER};
use crate::sdui::display::empty_text;
use crate::sdui::schema::{ClosureCtx, SchemaComponent};
use crate::sdui::{
    icons, push_assets, push_style, view, Alert, Badge, BadgeVariant, Button, Color, EmptyState,
    Lazy, RenderSink, RenderSsr, Size, Variant,
};

pub(super) fn render_diff_viewer(
    viewer: &DiffViewer,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let class = DIFF_VIEWER.default_classes();
    let label = viewer
        .label
        .as_ref()
        .map_or_else(|| ctx.sdui("sdui-versioning-diff-label"), |l| l.get(ctx));
    let only_changes = viewer.only_changes.get(ctx);
    let view_mode = viewer.view_mode.get(ctx);
    let stats = viewer.stats();
    let truncated = viewer
        .line_diff
        .as_ref()
        .is_some_and(|line| line.result.truncated);

    view! {
        <section
            class={class}
            aria-label={&label}
            data-diff-mode={view_mode.token()}
            data-only-changes={if only_changes { "true" } else { "false" }}
        >
            {Lazy::new(|s| render_toolbar(viewer, ctx, stats, only_changes, view_mode, s))}
            @if truncated {
                {Lazy::new(|s| {
                    Alert::warning(ctx.sdui("sdui-versioning-diff-truncated"))
                        .render_schema(ctx, s);
                })}
            }
            {Lazy::new(|s| {
                if let Some(fields) = &viewer.field_diff {
                    render_field_diff(viewer, fields, ctx, only_changes, s);
                }
                if let Some(lines) = &viewer.line_diff {
                    render_line_diff(viewer, lines, ctx, view_mode, s);
                }
            })}
        </section>
    }
    .render_to(sink);
    push_style(sink, versioning_style());
    push_style(sink, diff_style());
    push_assets(sink, &viewer.assets);
}

fn render_toolbar(
    viewer: &DiffViewer,
    ctx: &ClosureCtx<'_>,
    stats: DiffSummary,
    only_changes: bool,
    view_mode: DiffViewMode,
    sink: &mut RenderSink<'_>,
) {
    view! {
        <div class="kxed-diff-toolbar">
            {Lazy::new(|s| render_stats_badges(stats, ctx, s))}
            <div class="kxed-diff-controls">
                {Lazy::new(|s| {
                    if let Some(action) = &viewer.toggle_changes_action {
                        let toggle_label = if only_changes {
                            ctx.sdui("sdui-versioning-show-all")
                        } else {
                            ctx.sdui("sdui-versioning-only-changes")
                        };
                        let variant = if only_changes {
                            Variant::Light
                        } else {
                            Variant::Default
                        };
                        Button::make(toggle_label)
                            .action(action.get(ctx))
                            .icon(icons::filter())
                            .variant(variant)
                            .size(Size::Xs)
                            .render_with_context(ctx, s);
                    }
                    if viewer.line_diff.is_some() {
                        if let Some(action) = &viewer.view_mode_action {
                            render_mode_buttons(&action.get(ctx), view_mode, ctx, s);
                        }
                    }
                })}
            </div>
        </div>
    }
    .render_to(sink);
}

fn render_mode_buttons(
    action: &str,
    current: DiffViewMode,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let unified_variant = if current == DiffViewMode::Unified {
        Variant::Filled
    } else {
        Variant::Default
    };
    let split_variant = if current == DiffViewMode::Split {
        Variant::Filled
    } else {
        Variant::Default
    };
    view! {
        <div class="kxed-button-group" role="group">
            {Lazy::new(|s| {
                Button::make(ctx.sdui("sdui-versioning-view-unified"))
                    .action(action.to_owned())
                    .arguments(vec![serde_json::json!("unified")])
                    .icon(icons::list())
                    .variant(unified_variant)
                    .size(Size::Xs)
                    .render_with_context(ctx, s);
                Button::make(ctx.sdui("sdui-versioning-view-split"))
                    .action(action.to_owned())
                    .arguments(vec![serde_json::json!("split")])
                    .icon(icons::code())
                    .variant(split_variant)
                    .size(Size::Xs)
                    .render_with_context(ctx, s);
            })}
        </div>
    }
    .render_to(sink);
}

pub(super) fn render_stats_badges(
    stats: DiffSummary,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    view! {
        <div class="kxed-diff-stats" data-diff-stats="true">
            {Lazy::new(|s| {
                Badge::make(format!("+{}", stats.added))
                    .color(Color::Success)
                    .variant(BadgeVariant::Light)
                    .size(Size::Xs)
                    .render_schema(ctx, s);
                if stats.changed > 0 {
                    Badge::make(format!("~{}", stats.changed))
                        .color(Color::Warning)
                        .variant(BadgeVariant::Light)
                        .size(Size::Xs)
                        .render_schema(ctx, s);
                }
                Badge::make(format!("-{}", stats.removed))
                    .color(Color::Danger)
                    .variant(BadgeVariant::Light)
                    .size(Size::Xs)
                    .render_schema(ctx, s);
                if stats.redacted > 0 {
                    Badge::make(format!(
                        "{} {}",
                        ctx.sdui("sdui-versioning-diff-redacted-short"),
                        stats.redacted
                    ))
                    .color(Color::Gray)
                    .variant(BadgeVariant::Outline)
                    .size(Size::Xs)
                    .render_schema(ctx, s);
                }
            })}
        </div>
    }
    .render_to(sink);
}

fn render_field_diff(
    viewer: &DiffViewer,
    diff: &FieldDiff,
    ctx: &ClosureCtx<'_>,
    only_changes: bool,
    sink: &mut RenderSink<'_>,
) {
    let rows: Vec<&FieldDiffRow> = diff
        .rows()
        .iter()
        .filter(|row| !only_changes || row.kind.is_change())
        .collect();
    if rows.is_empty() {
        let message = viewer
            .empty_message
            .as_ref()
            .map_or_else(|| ctx.sdui("sdui-versioning-diff-empty"), |m| m.get(ctx));
        EmptyState::make()
            .simple()
            .description(message)
            .render_schema(ctx, sink);
        return;
    }
    let before_heading = viewer
        .base_label
        .as_ref()
        .map_or_else(|| ctx.sdui("sdui-versioning-diff-before"), |l| l.get(ctx));
    let after_heading = viewer
        .target_label
        .as_ref()
        .map_or_else(|| ctx.sdui("sdui-versioning-diff-after"), |l| l.get(ctx));
    let field_heading = ctx.sdui("sdui-versioning-diff-field");
    let status_heading = ctx.sdui("sdui-versioning-diff-status");

    view! {
        <div class="kxed-diff-fields-wrap">
            <table class="kxed-diff-fields">
                <thead>
                    <tr>
                        <th scope="col">{&field_heading}</th>
                        <th scope="col">{&status_heading}</th>
                        <th scope="col">{&before_heading}</th>
                        <th scope="col">{&after_heading}</th>
                    </tr>
                </thead>
                <tbody>
                    {Lazy::new(|s| {
                        for row in &rows {
                            render_field_row(row, ctx, s);
                        }
                    })}
                </tbody>
            </table>
        </div>
    }
    .render_to(sink);
}

fn render_field_row(row: &FieldDiffRow, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let row_class = format!("kxed-diff-row-{}", row.kind.token());
    let is_redacted = row.kind == FieldDiffKind::Redacted;
    let status_text = ctx.sdui(row.kind.i18n_key());
    let redacted_mask = ctx.sdui("sdui-versioning-diff-redacted");
    let show_key = row.label != row.field;

    view! {
        <tr class={&row_class} data-diff-field={&row.field} data-diff-kind={row.kind.token()}>
            <th scope="row">
                <div class="kxed-diff-field-name">
                    <span>{&row.label}</span>
                    @if show_key {
                        <span class="kxed-diff-field-key">{&row.field}</span>
                    }
                </div>
            </th>
            <td>
                {Lazy::new(|s| {
                    Badge::make(status_text.clone())
                        .color(row.kind.color())
                        .variant(BadgeVariant::Light)
                        .size(Size::Xs)
                        .render_schema(ctx, s);
                })}
            </td>
            @if is_redacted {
                <td colspan="2" data-diff-redacted="true">
                    <span class="kxed-diff-redacted-mask">
                        {icons::lock()}
                        <span>{&redacted_mask}</span>
                    </span>
                </td>
            } else {
                <td>
                    <span class="kxed-diff-value">
                        {row.before.as_deref().unwrap_or(empty_text())}
                    </span>
                </td>
                <td>
                    <span class="kxed-diff-value">
                        {row.after.as_deref().unwrap_or(empty_text())}
                    </span>
                </td>
            }
        </tr>
    }
    .render_to(sink);
}
