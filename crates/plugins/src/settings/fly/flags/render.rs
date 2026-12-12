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
    let col_feature = text(ctx, "features-col-feature");
    let col_status = text(ctx, "features-col-status");
    let col_actions = text(ctx, actions_col_key);
    let rows = kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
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
    });
    sink.render(kxed_view::view! {
        <div class="kxed-table-wrap">
            <div class="kxed-table-scroll">
                <table class="kxed-table kxed-features-table">
                    <thead class="kxed-table-head">
                        <tr>
                            <th class="kxed-table-header-cell" scope="col">{col_feature.as_str()}</th>
                            <th class="kxed-table-header-cell" scope="col">{col_status.as_str()}</th>
                            <th class="kxed-table-header-cell kxed-features-col-actions" scope="col">{col_actions.as_str()}</th>
                        </tr>
                    </thead>
                    <tbody class="kxed-table-body">
                        {rows}
                    </tbody>
                </table>
            </div>
        </div>
    });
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

    let identity = kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
        render_identity(item, label, description, sink);
    });
    let status = kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
        render_status(ctx, item, sink);
    });
    let actions = kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
        render_actions(ctx, item, has_scope, is_expanded, sink);
    });
    sink.render(kxed_view::view! {
        <tr class="kxed-table-row" data-feature={item.name.as_str()}>
            <td class="kxed-table-cell" data-wrap="true">{identity}</td>
            <td class="kxed-table-cell">{status}</td>
            <td class="kxed-table-cell">{actions}</td>
        </tr>
    });
}

fn render_identity(
    item: &FeatureSummary,
    label: Option<&str>,
    description: Option<&str>,
    sink: &mut RenderSink<'_>,
) {
    let display_label = label.filter(|display| *display != item.name);
    sink.render(kxed_view::view! {
        <div class="kxed-features-identity">
            <div class="kxed-features-heading">
                @match display_label {
                    Some(display) => {
                        <span class="kxed-features-label">{display}</span>
                        <code class="kxed-features-key">{item.name.as_str()}</code>
                    },
                    None => {
                        <code class="kxed-features-key kxed-features-key-primary">{item.name.as_str()}</code>
                    },
                }
            </div>
            @match description {
                Some(desc) => {
                    <p class="kxed-features-desc">{desc}</p>
                },
                None => {},
            }
        </div>
    });
}

fn render_status(ctx: &RenderCtx<'_>, item: &FeatureSummary, sink: &mut RenderSink<'_>) {
    let rollout_text = rollout_label(ctx, item.rollout);
    let note = match item.global {
        Some(_) => rollout_text.clone(),
        None => text(ctx, "features-global-default"),
    };
    let badge_view = kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| match item.global {
        Some(true) => ctx.render(
            Badge::make(text(ctx, "features-global-enabled")).color(Color::Success),
            sink,
        ),
        Some(false) => ctx.render(
            Badge::make(text(ctx, "features-global-disabled")).color(Color::Danger),
            sink,
        ),
        None => {
            let color = if item.rollout.is_all() {
                Color::Success
            } else if item.rollout.is_none() {
                Color::Gray
            } else {
                Color::Warning
            };
            ctx.render(Badge::make(rollout_text.clone()).color(color), sink);
        }
    });
    sink.render(kxed_view::view! {
        <div class="kxed-features-status">
            {badge_view}
            <span class="kxed-features-rollout-note">{note.as_str()}</span>
        </div>
    });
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

    let primary_actions = kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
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
    });

    sink.render(kxed_view::view! {
        <div class="kxed-table-row-actions kxed-features-actions">
            {primary_actions}
            @if has_scope {
                <span class="kxed-features-actions-divider"></span>
                {kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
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
                    ctx.render(toggle_btn, sink);
                })}
            }
        </div>
    });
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
