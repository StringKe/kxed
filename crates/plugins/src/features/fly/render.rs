//! 功能开关管理页的 SDUI 渲染：每个已声明开关一张区块（缺省放量、全局覆写操作与当前范围覆写列表），底部附新增/更新范围覆写表单。

use super::{GLOBAL_DISABLE, GLOBAL_ENABLE, GLOBAL_RESET, SCOPE_RESET, SCOPE_SAVE};
use crate::features::{FeatureRollout, FeatureSummary};
use kxed_core::audit::Actor;
use kxed_livecell::fly::sdui::elements::{HtmlDiv, HtmlP, HtmlSpan, ToHtml};
use kxed_livecell::fly::sdui::i18n::Builtin;
use kxed_livecell::fly::sdui::{
    render_form, Alert, Badge, Button, Color, EmptyState, Html, PageLanguage, RenderCtx,
    ResourcePage, Schema, SchemaRender, Section, Select, SelectOption, Size, TextInput, Toggle,
    Viewer,
};
use serde_json::{json, Value};
use std::sync::OnceLock;

pub(super) const SOURCES: &[(&str, &str)] = &[
    ("en", include_str!("en.ftl")),
    ("hi", include_str!("hi.ftl")),
    ("zh-CN", include_str!("zh-CN.ftl")),
];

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

pub(super) fn scope_form_schema(page: &impl PageLanguage, items: &[FeatureSummary]) -> Schema {
    let options: Vec<SelectOption> = items
        .iter()
        .map(|item| SelectOption::new(item.name.clone(), item.name.clone()))
        .collect();
    Schema::new()
        .component(
            Select::make("feature")
                .label(text(page, "features-field-feature"))
                .options(options)
                .required(),
        )
        .component(
            TextInput::make("scope")
                .label(text(page, "features-field-scope"))
                .helper_text(text(page, "features-field-scope-help"))
                .required(),
        )
        .component(
            Toggle::make("active")
                .label(text(page, "features-field-active"))
                .helper_text(text(page, "features-field-active-help")),
        )
}

pub(super) fn render_page(
    ctx: &RenderCtx<'_>,
    items: &[FeatureSummary],
    error: Option<&str>,
) -> Html {
    let mut body = Vec::new();
    if let Some(error) = error {
        body.push(ctx.render(Alert::error(error.to_owned())));
    }
    if items.is_empty() {
        body.push(
            ctx.render(
                EmptyState::make()
                    .title(text(ctx, "features-empty"))
                    .description(text(ctx, "features-empty-description")),
            ),
        );
    } else {
        for item in items {
            body.push(render_feature_section(ctx, item));
        }
        body.push(render_scope_form(ctx, items));
    }
    let title = text(ctx, "features-title");
    ResourcePage::make(title.clone())
        .title(title)
        .subheading(text(ctx, "features-subheading"))
        .render(ctx, Html::fragment(body))
}

fn render_feature_section(ctx: &RenderCtx<'_>, item: &FeatureSummary) -> Html {
    let rollout_badge = render_rollout_badge(ctx, item.rollout);
    let global_badge = match item.global {
        Some(true) => {
            ctx.render(Badge::make(text(ctx, "features-global-enabled")).color(Color::Success))
        }
        Some(false) => {
            ctx.render(Badge::make(text(ctx, "features-global-disabled")).color(Color::Danger))
        }
        None => ctx.render(Badge::make(text(ctx, "features-global-default")).color(Color::Gray)),
    };
    let status_row = HtmlDiv::new()
        .class("kxed-stack")
        .child(rollout_badge)
        .child(global_badge)
        .to_html();

    let mut controls = HtmlDiv::new()
        .class("kxed-stack")
        .child(
            ctx.render(
                Button::make(text(ctx, "features-enable-global"))
                    .color(Color::Success)
                    .size(Size::Sm)
                    .action(GLOBAL_ENABLE.to_owned())
                    .arguments(vec![json!(item.name)]),
            ),
        )
        .child(
            ctx.render(
                Button::make(text(ctx, "features-disable-global"))
                    .color(Color::Danger)
                    .size(Size::Sm)
                    .action(GLOBAL_DISABLE.to_owned())
                    .arguments(vec![json!(item.name)]),
            ),
        );
    if item.global.is_some() {
        controls = controls.child(
            ctx.render(
                Button::make(text(ctx, "features-reset-global"))
                    .ghost()
                    .size(Size::Sm)
                    .action(GLOBAL_RESET.to_owned())
                    .arguments(vec![json!(item.name)]),
            ),
        );
    }

    let scopes = render_scopes(ctx, item);
    let content = Html::fragment([status_row, controls.to_html(), scopes]);
    ctx.render(Section::make(item.name.clone()).child(content))
}

fn render_rollout_badge(ctx: &RenderCtx<'_>, rollout: FeatureRollout) -> Html {
    if rollout.is_all() {
        ctx.render(Badge::make(text(ctx, "features-rollout-all")).color(Color::Info))
    } else if rollout.is_none() {
        ctx.render(Badge::make(text(ctx, "features-rollout-none")).color(Color::Gray))
    } else {
        let percent = rollout.percent_value().unwrap_or(0);
        let label = messages().text_with(
            ctx,
            "features-rollout-percent",
            &[("percent", i64::from(percent).into())],
        );
        ctx.render(Badge::make(label).color(Color::Warning))
    }
}

fn render_scopes(ctx: &RenderCtx<'_>, item: &FeatureSummary) -> Html {
    if item.scopes.is_empty() {
        return HtmlP::new()
            .class("kxed-muted")
            .child(Html::text(&text(ctx, "features-scope-empty")))
            .to_html();
    }
    let mut rows = Vec::with_capacity(item.scopes.len() + 1);
    rows.push(
        HtmlP::new()
            .child(Html::text(&text(ctx, "features-scope-overrides")))
            .to_html(),
    );
    for entry in &item.scopes {
        let badge = if entry.active {
            ctx.render(Badge::make(text(ctx, "features-scope-enabled")).color(Color::Success))
        } else {
            ctx.render(Badge::make(text(ctx, "features-scope-disabled")).color(Color::Danger))
        };
        let reset = ctx.render(
            Button::make(text(ctx, "features-scope-reset"))
                .ghost()
                .size(Size::Sm)
                .action(SCOPE_RESET.to_owned())
                .arguments(vec![json!(item.name), json!(entry.scope)]),
        );
        rows.push(
            HtmlDiv::new()
                .class("kxed-stack")
                .child(HtmlSpan::new().child(Html::text(&entry.scope)))
                .child(badge)
                .child(reset)
                .to_html(),
        );
    }
    Html::fragment(rows)
}

fn render_scope_form(ctx: &RenderCtx<'_>, items: &[FeatureSummary]) -> Html {
    let submit = Button::make(text(ctx, "features-scope-save"))
        .action(SCOPE_SAVE)
        .color(Color::Primary);
    let form = render_form(ctx, scope_form_schema(ctx, items), submit, None);
    ctx.render(Section::make(text(ctx, "features-scope-form-heading")).child(form))
}
