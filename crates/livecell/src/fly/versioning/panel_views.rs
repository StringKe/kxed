//! `VersionHistoryPanel` 子视图渲染：双版本对比视图、只读快照字段卡片以及带影响预览与冲突提示的回滚二次确认框。

use super::contract::{VersionDiffPayload, VersionFieldValue, VersionSnapshot};
use super::panel::{
    RollbackConfirmState, VersionHistoryPanel, ACTION_VERSION_CANCEL_ROLLBACK,
    ACTION_VERSION_CONFIRM_ROLLBACK, ACTION_VERSION_REFRESH, ACTION_VERSION_SET_DIFF_MODE,
    ACTION_VERSION_SWAP_COMPARE, ACTION_VERSION_TOGGLE_ONLY_CHANGES,
};
use super::source::VersionHistorySource;
use crate::fly::i18n;
use crate::sdui::versioning::{DiffViewer, FieldDiff, LineDiff, VersionCompareBar, VersionOption};
use crate::sdui::{
    icons, view, Alert, Button, Card, Code, Color, Lazy, MessageArg, PreEscaped, RenderCtx,
    RenderSink, RenderSsr, RenderSsrExt, SchemaNode, SchemaRender, Size, Variant,
};

pub(super) fn render_compare_pane<S: VersionHistorySource>(
    panel: &VersionHistoryPanel<S>,
    base_id: &str,
    target_id: &str,
    diff: &VersionDiffPayload,
    ctx: RenderCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let options: Vec<VersionOption> = panel
        .versions
        .iter()
        .map(|v| VersionOption::new(v.id.as_str(), v.version_label.clone()).status(v.status))
        .collect();
    let mut viewer = DiffViewer::make()
        .field_diff(FieldDiff::new(diff.fields.clone()))
        .base_label(diff.base.version_label.clone())
        .target_label(diff.target.version_label.clone())
        .only_changes_if(panel.only_changes)
        .toggle_changes_action(ACTION_VERSION_TOGGLE_ONLY_CHANGES);
    if let (Some(before), Some(after)) = (&diff.before_text, &diff.after_text) {
        let mut lines = LineDiff::make(before, after).mode(panel.diff_mode);
        if let Some(lang) = &diff.text_language {
            lines = lines.language(lang.clone());
        }
        viewer = viewer
            .line_diff(lines)
            .view_mode(panel.diff_mode)
            .view_mode_action(ACTION_VERSION_SET_DIFF_MODE);
    }
    let stats = viewer.stats();
    let compare_bar = VersionCompareBar::make(options)
        .base(base_id.to_owned())
        .target(target_id.to_owned())
        .base_field(panel.base_field())
        .target_field(panel.target_field())
        .swap_action(ACTION_VERSION_SWAP_COMPARE)
        .only_changes_if(panel.only_changes)
        .toggle_changes_action(ACTION_VERSION_TOGGLE_ONLY_CHANGES)
        .stats(stats);
    ctx.render(compare_bar).render_to(sink);
    ctx.render(viewer).render_to(sink);
}

pub(super) fn render_snapshot_pane(
    snapshot: &VersionSnapshot,
    ctx: RenderCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let heading = format!(
        "{} · {}",
        snapshot.summary.version_label,
        i18n::text(&ctx, "fly-versioning-snapshot-fields", &[])
    );
    let redacted_text = crate::sdui::i18n::builtin().text(&ctx, "sdui-versioning-diff-redacted");
    let rows_view = view! {
        <div class="kxed-diff-fields-wrap">
            <table class="kxed-diff-fields">
                <tbody>
                    @for field in &snapshot.fields {
                        <tr data-snapshot-field={&field.key}>
                            <th scope="row">{&field.label}</th>
                            <td>
                                @match &field.value {
                                    VersionFieldValue::Redacted => {
                                        <span class="kxed-diff-redacted-mask" data-snapshot-redacted="true">
                                            {icons::lock()}
                                            <span>{&redacted_text}</span>
                                        </span>
                                    }
                                    other => {
                                        <span class="kxed-diff-value">
                                            {other.display_text().unwrap_or_default()}
                                        </span>
                                    }
                                }
                            </td>
                        </tr>
                    }
                </tbody>
            </table>
        </div>
    };
    let rows_html = PreEscaped(rows_view.render_to_string());
    let card = Card::make()
        .title(heading)
        .child(SchemaNode::view(rows_html));
    ctx.render(card).render_to(sink);

    if let Some(raw) = &snapshot.raw_text {
        let mut code = Code::block(raw.clone()).copyable();
        if let Some(lang) = &snapshot.raw_language {
            code = code.syntax(lang.clone());
        }
        let raw_card = Card::make()
            .title(i18n::text(&ctx, "fly-versioning-snapshot-raw", &[]))
            .child(SchemaNode::component(code));
        ctx.render(raw_card).render_to(sink);
    }
}

pub(super) fn render_rollback_dialog<S: VersionHistorySource>(
    panel: &VersionHistoryPanel<S>,
    confirm: &RollbackConfirmState,
    ctx: RenderCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let heading = i18n::text(&ctx, "fly-versioning-rollback-heading", &[]);
    let current_label = panel
        .versions
        .iter()
        .find(|v| v.id == confirm.expected_version)
        .map_or_else(
            || confirm.expected_version.as_str().to_owned(),
            |v| v.version_label.clone(),
        );
    let description = i18n::text(
        &ctx,
        "fly-versioning-rollback-description",
        &[
            ("current", MessageArg::from(current_label)),
            (
                "target",
                MessageArg::from(confirm.target.version_label.clone()),
            ),
        ],
    );
    let reason_label = i18n::text(&ctx, "fly-versioning-rollback-reason-label", &[]);
    let reason_placeholder = i18n::text(&ctx, "fly-versioning-rollback-reason-placeholder", &[]);
    let reason_model = format!("field:{}", panel.rollback_reason_field());

    view! {
        <div
            class="kxed-version-rollback-dialog"
            role="alertdialog"
            aria-modal="true"
            aria-label={&heading}
            data-rollback-dialog="true"
            data-rollback-conflict={if confirm.conflict { "true" } else { "false" }}
        >
            <p class="kxed-version-banner-heading">
                {icons::alert_triangle()}
                <span>{&heading}</span>
            </p>
            <p class="kxed-version-summary">{&description}</p>
            {Lazy::new(|s| {
                if let Some(error) = &confirm.error {
                    ctx.render(Alert::error(error.clone())).render_to(s);
                }
                if let Some(impact) = &confirm.impact_diff {
                    let impact_title = i18n::text(&ctx, "fly-versioning-rollback-impact", &[]);
                    let viewer = DiffViewer::fields(FieldDiff::new(impact.fields.clone()))
                        .label(impact_title)
                        .only_changes();
                    ctx.render(viewer).render_to(s);
                }
            })}
            <label class="kxed-version-compare-field">
                <span class="kxed-version-compare-label">{&reason_label}</span>
                <textarea
                    class="kxed-version-rollback-textarea"
                    placeholder={&reason_placeholder}
                    data-livecell-model={&reason_model}
                    data-livecell-events="input,change"
                >{&confirm.reason}</textarea>
            </label>
            <div class="kxed-version-actions">
                {Lazy::new(|s| {
                    ctx.render(
                        Button::make(i18n::text(&ctx, "fly-versioning-rollback-cancel", &[]))
                            .action(ACTION_VERSION_CANCEL_ROLLBACK)
                            .variant(Variant::Default)
                            .size(Size::Sm),
                    )
                    .render_to(s);
                    if confirm.conflict {
                        ctx.render(
                            Button::make(i18n::text(&ctx, "fly-versioning-rollback-refresh", &[]))
                                .action(ACTION_VERSION_REFRESH)
                                .icon(icons::refresh())
                                .variant(Variant::Outline)
                                .size(Size::Sm),
                        )
                        .render_to(s);
                    } else {
                        ctx.render(
                            Button::make(i18n::text(&ctx, "fly-versioning-rollback-confirm", &[]))
                                .action(ACTION_VERSION_CONFIRM_ROLLBACK)
                                .icon(icons::undo())
                                .color(Color::Danger)
                                .variant(Variant::Filled)
                                .size(Size::Sm),
                        )
                        .render_to(s);
                    }
                })}
            </div>
        </div>
    }
    .render_to(sink);
}
