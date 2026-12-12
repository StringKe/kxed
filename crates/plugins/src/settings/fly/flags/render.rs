//! 功能开关管理页的 SDUI 渲染：全宽紧凑三列表格展示业务名称、放量与生效态、克制轻量操作组及范围覆写展开入口。

use super::scopes::render_expanded_row;
use super::{FeaturesPage, GLOBAL_DISABLE, GLOBAL_ENABLE, GLOBAL_RESET, SCOPE_TOGGLE};
use crate::settings::{FeatureMeta, FeatureRollout, FeatureSummary};
use kxed_core::audit::Actor;
use kxed_livecell::fly::sdui::i18n::Builtin;
use kxed_livecell::fly::sdui::{
    push_style, Alert, Badge, Button, Color, EmptyState, Lazy, PageLanguage, RenderCtx, RenderSink,
    ResourcePage, SchemaRender, Size, Style, Viewer,
};
use serde_json::{json, Value};
use std::sync::OnceLock;

pub(super) const SOURCES: &[(&str, &str)] = &[
    ("en", include_str!("en.ftl")),
    ("hi", include_str!("hi.ftl")),
    ("zh-CN", include_str!("zh-CN.ftl")),
];

pub(super) fn page_style() -> Style {
    kxed_livecell::style!(file: "src/settings/fly/flags/features.css")
}

pub(super) fn messages() -> &'static Builtin {
    static MESSAGES: OnceLock<Builtin> = OnceLock::new();
    MESSAGES.get_or_init(|| Builtin::new(SOURCES).expect("features page catalogs parse"))
}

pub(super) fn text(page: &impl PageLanguage, key: &str) -> String {
    messages().text(page, key)
}

pub(super) fn parse_bool(raw: Option<&Value>) -> bool {
    match raw {
        Some(Value::Bool(on)) => *on,
        Some(Value::String(text)) => matches!(text.as_str(), "true" | "on" | "1"),
        _ => false,
    }
}

pub(super) fn viewer_actor(viewer: &Viewer) -> Actor {
    let guard = viewer.guard().unwrap_or("user");
    let subject = viewer.impersonator().or_else(|| viewer.subject());
    subject
        .and_then(|id| Actor::new(guard, id).ok())
        .unwrap_or_else(Actor::system)
}

pub(super) fn render_page(ctx: &RenderCtx<'_>, page: &FeaturesPage, sink: &mut RenderSink<'_>) {
    let title = text(ctx, "features-title");
    ResourcePage::make(title.clone())
        .title(title)
        .subheading(text(ctx, "features-subheading"))
        .render(
            ctx,
            Lazy(|body: &mut RenderSink<'_>| {
                if let Some(error) = page.error.as_deref() {
                    ctx.render(Alert::error(error.to_owned()), body);
                }
                if page.items.is_empty() {
                    ctx.render(
                        EmptyState::make()
                            .title(text(ctx, "features-empty"))
                            .description(text(ctx, "features-empty-description")),
                        body,
                    );
                } else {
                    render_table(ctx, page, body);
                }
            }),
            sink,
        );
    push_style(sink, page_style());
}

fn render_table(ctx: &RenderCtx<'_>, page: &FeaturesPage, sink: &mut RenderSink<'_>) {
    let any_scoped = page
        .items
        .iter()
        .any(|item| page.scope_config(&item.name).is_some());
    let actions_col_key = if any_scoped {
        "features-col-actions"
    } else {
        "features-col-actions-global"
    };
    sink.buf.push_static(
        r#"<div class="kxed-table-wrap"><div class="kxed-table-scroll"><table class="kxed-table kxed-features-table"><thead class="kxed-table-head"><tr><th class="kxed-table-header-cell" scope="col">"#,
    );
    sink.buf.push_escaped(&text(ctx, "features-col-feature"));
    sink.buf
        .push_static(r#"</th><th class="kxed-table-header-cell" scope="col">"#);
    sink.buf.push_escaped(&text(ctx, "features-col-status"));
    sink.buf.push_static(
        r#"</th><th class="kxed-table-header-cell kxed-features-col-actions" scope="col">"#,
    );
    sink.buf.push_escaped(&text(ctx, actions_col_key));
    sink.buf
        .push_static(r#"</th></tr></thead><tbody class="kxed-table-body">"#);

    for item in &page.items {
        let scope_input = page.scope_input(&item.name);
        let has_scope = scope_input.is_some();
        let is_expanded = has_scope && page.expanded.as_deref() == Some(item.name.as_str());
        let page_meta = page.shared.metas.get(&item.name);
        render_feature_row(ctx, item, page_meta, has_scope, is_expanded, sink);
        if is_expanded {
            if let Some(input) = scope_input {
                let load_error = page.scope_load_errors.contains_key(&item.name);
                render_expanded_row(ctx, item, input, load_error, sink);
            }
        }
    }

    sink.buf.push_static("</tbody></table></div></div>");
}

fn render_feature_row(
    ctx: &RenderCtx<'_>,
    item: &FeatureSummary,
    page_meta: Option<&FeatureMeta>,
    has_scope: bool,
    is_expanded: bool,
    sink: &mut RenderSink<'_>,
) {
    let label = page_meta
        .and_then(|meta| meta.label.as_deref())
        .or(item.label.as_deref());
    let description = page_meta
        .and_then(|meta| meta.description.as_deref())
        .or(item.description.as_deref());

    sink.buf
        .push_static(r#"<tr class="kxed-table-row" data-feature=""#);
    sink.buf.push_attr_escaped(&item.name);
    sink.buf
        .push_static(r#""><td class="kxed-table-cell" data-wrap="true">"#);
    render_identity(item, label, description, sink);
    sink.buf.push_static(r#"</td><td class="kxed-table-cell">"#);
    render_status(ctx, item, sink);
    sink.buf.push_static(r#"</td><td class="kxed-table-cell">"#);
    render_actions(ctx, item, has_scope, is_expanded, sink);
    sink.buf.push_static("</td></tr>");
}

fn render_identity(
    item: &FeatureSummary,
    label: Option<&str>,
    description: Option<&str>,
    sink: &mut RenderSink<'_>,
) {
    sink.buf
        .push_static(r#"<div class="kxed-features-identity"><div class="kxed-features-heading">"#);
    match label {
        Some(display) if display != item.name => {
            sink.buf.push_static(r#"<span class="kxed-features-label">"#);
            sink.buf.push_escaped(display);
            sink.buf
                .push_static(r#"</span><code class="kxed-features-key">"#);
            sink.buf.push_escaped(&item.name);
            sink.buf.push_static("</code>");
        }
        _ => {
            sink.buf
                .push_static(r#"<code class="kxed-features-key kxed-features-key-primary">"#);
            sink.buf.push_escaped(&item.name);
            sink.buf.push_static("</code>");
        }
    }
    sink.buf.push_static("</div>");
    if let Some(desc) = description {
        sink.buf.push_static(r#"<p class="kxed-features-desc">"#);
        sink.buf.push_escaped(desc);
        sink.buf.push_static("</p>");
    }
    sink.buf.push_static("</div>");
}

fn render_status(ctx: &RenderCtx<'_>, item: &FeatureSummary, sink: &mut RenderSink<'_>) {
    let rollout_text = rollout_label(ctx, item.rollout);
    sink.buf.push_static(r#"<div class="kxed-features-status">"#);
    let note = match item.global {
        Some(true) => {
            ctx.render(
                Badge::make(text(ctx, "features-global-enabled")).color(Color::Success),
                sink,
            );
            rollout_text
        }
        Some(false) => {
            ctx.render(
                Badge::make(text(ctx, "features-global-disabled")).color(Color::Danger),
                sink,
            );
            rollout_text
        }
        None => {
            let color = if item.rollout.is_all() {
                Color::Success
            } else if item.rollout.is_none() {
                Color::Gray
            } else {
                Color::Warning
            };
            ctx.render(Badge::make(rollout_text).color(color), sink);
            text(ctx, "features-global-default")
        }
    };
    sink.buf
        .push_static(r#"<span class="kxed-features-rollout-note">"#);
    sink.buf.push_escaped(&note);
    sink.buf.push_static("</span></div>");
}

fn render_actions(
    ctx: &RenderCtx<'_>,
    item: &FeatureSummary,
    has_scope: bool,
    is_expanded: bool,
    sink: &mut RenderSink<'_>,
) {
    let effective_all_on =
        item.global == Some(true) || (item.global.is_none() && item.rollout.is_all());
    let effective_all_off =
        item.global == Some(false) || (item.global.is_none() && item.rollout.is_none());

    let enable_btn = if effective_all_on {
        Button::make(text(ctx, "features-enable-global"))
            .ghost()
            .size(Size::Sm)
            .disabled()
    } else {
        Button::make(text(ctx, "features-enable-global"))
            .outlined()
            .color(Color::Success)
            .size(Size::Sm)
            .action(GLOBAL_ENABLE.to_owned())
            .arguments(vec![json!(item.name)])
    };

    let disable_btn = if effective_all_off {
        Button::make(text(ctx, "features-disable-global"))
            .ghost()
            .size(Size::Sm)
            .disabled()
    } else {
        Button::make(text(ctx, "features-disable-global"))
            .outlined()
            .color(Color::Danger)
            .size(Size::Sm)
            .action(GLOBAL_DISABLE.to_owned())
            .arguments(vec![json!(item.name)])
    };

    sink.buf
        .push_static(r#"<div class="kxed-table-row-actions kxed-features-actions">"#);
    ctx.render(enable_btn, sink);
    ctx.render(disable_btn, sink);

    if item.global.is_some() {
        ctx.render(
            Button::make(text(ctx, "features-reset-global"))
                .ghost()
                .size(Size::Sm)
                .action(GLOBAL_RESET.to_owned())
                .arguments(vec![json!(item.name)]),
            sink,
        );
    }

    if has_scope {
        let scope_count = item.scopes.len();
        let scope_label = messages().text_with(
            ctx,
            "features-scope-manage",
            &[("count", (scope_count as i64).into())],
        );
        let mut toggle_btn = Button::make(scope_label)
            .size(Size::Sm)
            .class("kxed-features-scope-toggle")
            .extra_attribute("aria-expanded", if is_expanded { "true" } else { "false" })
            .action(SCOPE_TOGGLE.to_owned())
            .arguments(vec![json!(item.name)]);
        toggle_btn = if scope_count > 0 {
            toggle_btn.light().color(Color::Info)
        } else {
            toggle_btn.ghost()
        };

        sink.buf
            .push_static(r#"<span class="kxed-features-actions-divider"></span>"#);
        ctx.render(toggle_btn, sink);
    }

    sink.buf.push_static("</div>");
}

fn rollout_label(ctx: &RenderCtx<'_>, rollout: FeatureRollout) -> String {
    if rollout.is_all() {
        text(ctx, "features-rollout-all")
    } else if rollout.is_none() {
        text(ctx, "features-rollout-none")
    } else {
        let percent = rollout.percent_value().unwrap_or(0);
        messages().text_with(
            ctx,
            "features-rollout-percent",
            &[("percent", i64::from(percent).into())],
        )
    }
}
