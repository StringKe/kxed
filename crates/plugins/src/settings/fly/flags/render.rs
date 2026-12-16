//! 功能开关管理页的 SDUI 渲染：全宽紧凑三列表格展示业务名称、放量与生效态、克制轻量操作组及范围覆写展开入口。

use super::scopes::render_expanded_row;
use super::{FeaturesPage, GLOBAL_DISABLE, GLOBAL_ENABLE, GLOBAL_RESET, SCOPE_TOGGLE};
use crate::settings::{FeatureRollout, FeatureSummary};
use kxed_core::audit::Actor;
use kxed_livecell::fly::sdui::i18n::Builtin;
use kxed_livecell::fly::sdui::{
    Alert, Badge, Button, Color, EmptyState, PageLanguage, RenderCtx, RenderSsr, ResourcePage,
    SchemaRender, Size, Style, View, Viewer,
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

pub(super) fn render_page<'a>(ctx: RenderCtx<'a>, page: &'a FeaturesPage) -> impl RenderSsr + 'a {
    let title = text(&ctx, "features-title");
    let error = page
        .error
        .as_ref()
        .map(|error| ctx.render(Alert::error(error.clone())));
    let empty = page.items.is_empty().then(|| {
        ctx.render(
            EmptyState::make()
                .title(text(&ctx, "features-empty"))
                .description(text(&ctx, "features-empty-description")),
        )
    });
    let table = (!page.items.is_empty()).then(|| render_table(ctx, page));
    ResourcePage::make(title.clone())
        .title(title)
        .subheading(text(&ctx, "features-subheading"))
        .render(ctx, (error, empty, table))
}

fn render_table<'a>(ctx: RenderCtx<'a>, page: &'a FeaturesPage) -> impl View + 'a {
    let any_scoped = page
        .items
        .iter()
        .any(|item| page.scope_config(&item.name).is_some());
    let actions_col_key = if any_scoped {
        "features-col-actions"
    } else {
        "features-col-actions-global"
    };
    let col_feature = text(&ctx, "features-col-feature");
    let col_status = text(&ctx, "features-col-status");
    let col_actions = text(&ctx, actions_col_key);
    kxed_view::view! {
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
                        @for item in &page.items key=item.name.as_str() {
                            {render_feature_row(ctx, page, item)}
                        }
                    </tbody>
                </table>
            </div>
        </div>
    }
}

fn render_feature_row<'a>(
    ctx: RenderCtx<'a>,
    page: &'a FeaturesPage,
    item: &'a FeatureSummary,
) -> impl RenderSsr + 'a {
    let scope_input = page.scope_input(&item.name);
    let expanded = scope_input.filter(|_| page.expanded.as_deref() == Some(item.name.as_str()));
    let page_meta = page.shared.metas.get(&item.name);
    let label = page_meta
        .and_then(|meta| meta.label.as_deref())
        .or(item.label.as_deref());
    let description = page_meta
        .and_then(|meta| meta.description.as_deref())
        .or(item.description.as_deref());

    let hide_key = page_meta.is_some_and(|meta| meta.hide_key);
    let identity = render_identity(item, label, description, hide_key);
    let status = render_status(ctx, item);
    let actions = render_actions(ctx, item, scope_input.is_some(), expanded.is_some());
    let row = kxed_view::view! {
        <tr class="kxed-table-row" data-feature={item.name.as_str()}>
            <td class="kxed-table-cell" data-wrap="true">{identity}</td>
            <td class="kxed-table-cell">{status}</td>
            <td class="kxed-table-cell">{actions}</td>
        </tr>
    };
    let panel = expanded.map(|input| {
        let load_error = page.scope_load_errors.contains_key(&item.name);
        render_expanded_row(ctx, item, input, load_error)
    });
    (row, panel)
}

fn render_identity<'a>(
    item: &'a FeatureSummary,
    label: Option<&'a str>,
    description: Option<&'a str>,
    hide_key: bool,
) -> impl View + 'a {
    let display_label = label.filter(|display| *display != item.name);
    kxed_view::view! {
        <div class="kxed-features-identity">
            <div class="kxed-features-heading">
                @match display_label {
                    Some(display) if hide_key => {
                        <span class="kxed-features-label" title={item.name.as_str()}>{display}</span>
                    },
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
    }
}

fn render_status<'a>(ctx: RenderCtx<'a>, item: &FeatureSummary) -> impl View + 'a {
    let rollout = rollout_label(&ctx, item.rollout);
    let (badge, note) = match item.global {
        Some(true) => (
            Badge::make(text(&ctx, "features-global-enabled")).color(Color::Success),
            rollout,
        ),
        Some(false) => (
            Badge::make(text(&ctx, "features-global-disabled")).color(Color::Danger),
            rollout,
        ),
        None => {
            let color = if item.rollout.is_all() {
                Color::Success
            } else if item.rollout.is_none() {
                Color::Gray
            } else {
                Color::Warning
            };
            (
                Badge::make(rollout).color(color),
                text(&ctx, "features-global-default"),
            )
        }
    };
    let badge = ctx.render(badge);
    kxed_view::view! {
        <div class="kxed-features-status">
            {badge}
            <span class="kxed-features-rollout-note">{note.as_str()}</span>
        </div>
    }
}

fn render_actions<'a>(
    ctx: RenderCtx<'a>,
    item: &FeatureSummary,
    has_scope: bool,
    is_expanded: bool,
) -> impl View + 'a {
    let effective_all_on =
        item.global == Some(true) || (item.global.is_none() && item.rollout.is_all());
    let effective_all_off =
        item.global == Some(false) || (item.global.is_none() && item.rollout.is_none());

    let global_action = |label: &str, target: &str, color, disabled| {
        let button = Button::make(text(&ctx, label)).size(Size::Xs);
        let button = if disabled {
            button.subtle().disabled()
        } else {
            button
                .outline()
                .color(color)
                .action(target.to_owned())
                .arguments(vec![json!(item.name)])
        };
        ctx.render(button)
    };
    let enable = global_action(
        "features-enable-global",
        GLOBAL_ENABLE,
        Color::Success,
        effective_all_on,
    );
    let disable = global_action(
        "features-disable-global",
        GLOBAL_DISABLE,
        Color::Danger,
        effective_all_off,
    );
    let reset = item.global.map(|_| {
        ctx.render(
            Button::make(text(&ctx, "features-reset-global"))
                .subtle()
                .color(Color::Gray)
                .size(Size::Xs)
                .action(GLOBAL_RESET.to_owned())
                .arguments(vec![json!(item.name)]),
        )
    });
    let primary_actions = (enable, disable, reset);
    let toggle = has_scope.then(|| {
        let scope_count = item.scopes.len();
        let scope_label = messages().text_with(
            &ctx,
            "features-scope-manage",
            &[("count", (scope_count as i64).into())],
        );
        let button = Button::make(scope_label)
            .size(Size::Xs)
            .class("kxed-features-scope-toggle")
            .extra_attribute("aria-expanded", if is_expanded { "true" } else { "false" })
            .action(SCOPE_TOGGLE.to_owned())
            .arguments(vec![json!(item.name)]);
        ctx.render(if scope_count > 0 {
            button.light().color(Color::Info)
        } else {
            button.subtle().color(Color::Gray)
        })
    });
    kxed_view::view! {
        <div class="kxed-table-row-actions kxed-features-actions">
            {primary_actions}
            @if has_scope {
                <span class="kxed-features-actions-divider"></span>
                {toggle}
            }
        </div>
    }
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
