//! `VersionHistoryPanel` 外壳、预览横幅与版本时间线的同步渲染。

use super::contract::{VersionId, VersionSnapshot, VersionSummary};
use super::panel::{
    VersionHistoryPanel, VersionPanelMode, VersionPanelView, ACTION_VERSION_COMPARE_CURRENT,
    ACTION_VERSION_LOAD_MORE, ACTION_VERSION_OPEN_ROLLBACK, ACTION_VERSION_PREVIEW,
    ACTION_VERSION_PUBLISH, ACTION_VERSION_RETURN_CURRENT, ACTION_VERSION_SELECT_COMPARE,
};
use super::panel_views::{render_compare_pane, render_rollback_dialog, render_snapshot_pane};
use super::source::VersionHistorySource;
use crate::fly::i18n;
use crate::sdui::versioning::{VersionBanner, VersionItem, VersionStatus, VersionTimeline};
use crate::sdui::{
    icons, view, Alert, Button, Color, Drawer, Lazy, OverlaySize, RenderCtx, RenderSink, RenderSsr,
    Schema, SchemaRender, Size, Variant,
};
use serde_json::Value;

pub(super) fn render_panel<'a, S: VersionHistorySource>(
    panel: &'a VersionHistoryPanel<S>,
    ctx: RenderCtx<'a>,
) -> impl RenderSsr + 'a {
    Lazy::new(move |sink: &mut RenderSink<'_>| match &panel.mode {
        VersionPanelMode::Drawer { key } => {
            let heading = i18n::text(&ctx, "fly-versioning-panel-title", &[]);
            let body_html = {
                let mut buf = crate::HtmlBuffer::new();
                let mut assets = crate::AssetCollector::new();
                let mut inner = RenderSink::new(&mut buf, &mut assets);
                render_workspace(panel, ctx, &mut inner);
                let collected = assets.finish();
                sink.assets.extend_assets(&collected);
                crate::PreEscaped(buf.into_string())
            };
            let drawer = Drawer::make(key.clone())
                .heading(heading)
                .size(OverlaySize::Xl)
                .schema(Schema::new().view(body_html));
            ctx.render(drawer).render_to(sink);
        }
        VersionPanelMode::Page | VersionPanelMode::Embedded => {
            render_workspace(panel, ctx, sink);
        }
    })
}

fn render_workspace<S: VersionHistorySource>(
    panel: &VersionHistoryPanel<S>,
    ctx: RenderCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    if let Some(error) = &panel.error {
        let alert = Alert::error(error.localized_message(&ctx));
        ctx.render(alert).render_to(sink);
        return;
    }
    let title = i18n::text(&ctx, "fly-versioning-panel-title", &[]);
    let is_page = matches!(panel.mode, VersionPanelMode::Page);
    view! {
        <section
            class="kxed-version-panel"
            aria-label={&title}
            data-version-panel-mode={if is_page { "page" } else { "embedded" }}
        >
            @if is_page {
                <header class="kxed-version-header">
                    <h1>{&title}</h1>
                    @if let Some(ref resource_label) = panel.resource_label {
                        <span class="kxed-version-meta">{resource_label}</span>
                    }
                </header>
            }
            {Lazy::new(|s| {
                if let Some(snapshot) = &panel.preview_snapshot {
                    if snapshot.is_historical() {
                        render_preview_banner(panel, snapshot, ctx, s);
                    }
                }
                if let Some(confirm) = &panel.rollback_confirm {
                    render_rollback_dialog(panel, confirm, ctx, s);
                }
            })}
            <div class="kxed-version-panel-grid">
                <div>{Lazy::new(|s| render_timeline(panel, ctx, s))}</div>
                <div class="kxed-version-panel-main">
                    {Lazy::new(|s| render_main_pane(panel, ctx, s))}
                </div>
            </div>
        </section>
    }
    .render_to(sink);
}

fn render_preview_banner<S: VersionHistorySource>(
    panel: &VersionHistoryPanel<S>,
    snapshot: &VersionSnapshot,
    ctx: RenderCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let mut banner = VersionBanner::make(snapshot.summary.version_label.clone())
        .status(snapshot.summary.status)
        .created_at(snapshot.summary.created_at.clone())
        .return_action(ACTION_VERSION_RETURN_CURRENT);
    if let Some(author) = &snapshot.summary.author {
        banner = banner.author(author.display_name.clone());
    }
    if panel.permissions.can_compare() {
        banner = banner
            .compare_action(ACTION_VERSION_COMPARE_CURRENT)
            .compare_arguments(vec![Value::String(snapshot.summary.id.as_str().to_owned())]);
    }
    if panel.permissions.can_rollback() {
        banner = banner
            .rollback_action(ACTION_VERSION_OPEN_ROLLBACK)
            .rollback_arguments(vec![Value::String(snapshot.summary.id.as_str().to_owned())]);
    }
    ctx.render(banner).render_to(sink);
}

fn render_timeline<S: VersionHistorySource>(
    panel: &VersionHistoryPanel<S>,
    ctx: RenderCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let active_id = match &panel.view {
        VersionPanelView::Preview(id) => Some(id),
        _ => None,
    };
    let compare_base = match &panel.view {
        VersionPanelView::Compare { base, .. } => Some(base),
        _ => panel.compare_selection.first(),
    };
    let compare_target = match &panel.view {
        VersionPanelView::Compare { target, .. } => Some(target),
        _ => panel.compare_selection.get(1),
    };
    let items: Vec<VersionItem> = panel
        .versions
        .iter()
        .map(|summary| {
            build_timeline_item(panel, summary, active_id, compare_base, compare_target, ctx)
        })
        .collect();
    let mut timeline = VersionTimeline::make()
        .items(items)
        .has_more(panel.next_cursor.is_some());
    if panel.next_cursor.is_some() {
        timeline = timeline.load_more_action(ACTION_VERSION_LOAD_MORE);
    }
    ctx.render(timeline).render_to(sink);
}

fn build_timeline_item<S: VersionHistorySource>(
    panel: &VersionHistoryPanel<S>,
    summary: &VersionSummary,
    active_id: Option<&VersionId>,
    compare_base: Option<&VersionId>,
    compare_target: Option<&VersionId>,
    ctx: RenderCtx<'_>,
) -> VersionItem {
    let id_str = summary.id.as_str().to_owned();
    let mut item = VersionItem::make(
        id_str.clone(),
        summary.version_label.clone(),
        summary.status,
    )
    .summary(summary.summary.clone())
    .created_at(summary.created_at.clone())
    .tags(summary.tags.clone())
    .with_active(active_id == Some(&summary.id))
    .with_compare_base(compare_base == Some(&summary.id))
    .with_compare_target(compare_target == Some(&summary.id));
    if let Some(author) = &summary.author {
        item = item.author(author.display_name.clone());
    }
    if let Some(relative) = &summary.relative_hint {
        item = item.relative_hint(relative.clone());
    }
    if panel.permissions.can_view() {
        item = item.preview_action(ACTION_VERSION_PREVIEW);
    }
    if panel.permissions.can_compare() {
        item = item.compare_select_action(ACTION_VERSION_SELECT_COMPARE);
        if panel.current_version.as_ref() != Some(&summary.id) {
            item = item.action(
                Button::make(i18n::text(
                    &ctx,
                    "fly-versioning-action-compare-current",
                    &[],
                ))
                .action(ACTION_VERSION_COMPARE_CURRENT)
                .arguments(vec![Value::String(id_str.clone())])
                .variant(Variant::Subtle)
                .size(Size::CompactXs),
            );
        }
    }
    let is_current =
        summary.status.is_current() || panel.current_version.as_ref() == Some(&summary.id);
    if panel.permissions.can_rollback() && !is_current {
        item = item.action(
            Button::make(i18n::text(&ctx, "fly-versioning-action-rollback", &[]))
                .action(ACTION_VERSION_OPEN_ROLLBACK)
                .arguments(vec![Value::String(id_str.clone())])
                .icon(icons::undo())
                .color(Color::Danger)
                .variant(Variant::Subtle)
                .size(Size::CompactXs),
        );
    }
    if panel.permissions.can_publish()
        && matches!(
            summary.status,
            VersionStatus::Draft | VersionStatus::Scheduled
        )
    {
        item = item.action(
            Button::make(i18n::text(&ctx, "fly-versioning-action-publish", &[]))
                .action(ACTION_VERSION_PUBLISH)
                .arguments(vec![Value::String(id_str)])
                .icon(icons::check_circle())
                .color(Color::Success)
                .variant(Variant::Subtle)
                .size(Size::CompactXs),
        );
    }
    item
}

fn render_main_pane<S: VersionHistorySource>(
    panel: &VersionHistoryPanel<S>,
    ctx: RenderCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    match &panel.view {
        VersionPanelView::Compare { base, target } => {
            if let Some(diff) = &panel.compare_diff {
                render_compare_pane(panel, base.as_str(), target.as_str(), diff, ctx, sink);
            }
        }
        VersionPanelView::Preview(_) => {
            if let Some(snapshot) = &panel.preview_snapshot {
                render_snapshot_pane(snapshot, ctx, sink);
            }
        }
        VersionPanelView::Timeline => {}
    }
}
