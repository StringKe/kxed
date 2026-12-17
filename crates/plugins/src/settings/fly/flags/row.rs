//! 功能开关页的单个开关：左侧开关、右侧名称与说明，下方是放量与生效态行与范围覆写展开区。

use super::render::{messages, text};
use super::scopes::render_expanded_row;
use super::{FeaturesPage, GLOBAL_DISABLE, GLOBAL_ENABLE, GLOBAL_RESET, SCOPE_TOGGLE};
use crate::settings::{FeatureRollout, FeatureSummary};
use kxed_livecell::fly::sdui::{
    Badge, Button, Color, Popconfirm, RenderCtx, RenderSsr, SchemaRender, Size, View,
};
use serde_json::json;

pub(super) fn render_feature<'a>(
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

    let switch = render_switch(ctx, item, label.unwrap_or(item.name.as_str()));
    let identity = render_identity(item, label, description, hide_key);
    let rollout = render_rollout(ctx, item, scope_input.is_some(), expanded.is_some());
    let panel = expanded.map(|input| {
        let load_error = page.scope_load_errors.contains_key(&item.name);
        render_expanded_row(ctx, item, input, load_error)
    });
    kxed_view::view! {
        <div class="kxed-features-item" data-feature={item.name.as_str()}>
            <div class="kxed-features-main">
                {switch}
                {identity}
            </div>
            {rollout}
            {panel}
        </div>
    }
}

/// 开关表示当前是否全量开启；点击按当前态切换成全局强制关闭或开启。
fn render_switch<'a>(ctx: RenderCtx<'a>, item: &FeatureSummary, name: &str) -> impl RenderSsr + 'a {
    let on = item.global == Some(true) || (item.global.is_none() && item.rollout.is_all());
    let target = if on { GLOBAL_DISABLE } else { GLOBAL_ENABLE };
    ctx.render(
        Button::make(String::new())
            .class("kxed-features-switch")
            .extra_attribute("role", "switch")
            .extra_attribute("aria-checked", if on { "true" } else { "false" })
            .extra_attribute("aria-label", name.to_owned())
            .action(target.to_owned())
            .arguments(vec![json!(item.name)]),
    )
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

fn render_rollout<'a>(
    ctx: RenderCtx<'a>,
    item: &'a FeatureSummary,
    has_scope: bool,
    is_expanded: bool,
) -> impl View + 'a {
    let heading = text(&ctx, "features-status-label");
    let (badge, note) = match item.global {
        Some(true) => (
            Badge::make(text(&ctx, "features-global-enabled")).color(Color::Info),
            text(&ctx, "features-global-overridden"),
        ),
        Some(false) => (
            Badge::make(text(&ctx, "features-global-disabled")).color(Color::Warning),
            text(&ctx, "features-global-overridden"),
        ),
        None => {
            let color = if item.rollout.is_all() {
                Color::Success
            } else if item.rollout.is_none() {
                Color::Gray
            } else {
                Color::Info
            };
            (
                Badge::make(rollout_label(&ctx, item.rollout)).color(color),
                text(&ctx, "features-global-default"),
            )
        }
    };
    let badge = ctx.render(badge);
    let scope_toggle = has_scope.then(|| render_scope_toggle(ctx, item, is_expanded));
    // 弹层确认后才调用 GLOBAL_RESET；跟随默认时没有覆盖可恢复，按钮禁用。
    let reset = ctx.render(
        Popconfirm::make(GLOBAL_RESET.to_owned())
            .key(format!("reset:{}", item.name))
            .title(text(&ctx, "features-reset-confirm"))
            .confirm_color(Color::Primary)
            .arguments(vec![json!(item.name)])
            .label(text(&ctx, "features-reset-global"))
            .variant_default()
            .size(Size::Xs)
            .disabled_if(item.global.is_none()),
    );
    kxed_view::view! {
        <div class="kxed-features-rollout">
            <span class="kxed-features-rollout-label">{heading.as_str()}</span>
            {badge}
            <span class="kxed-features-rollout-note">{note.as_str()}</span>
            {scope_toggle}
            {reset}
        </div>
    }
}

fn render_scope_toggle<'a>(
    ctx: RenderCtx<'a>,
    item: &FeatureSummary,
    is_expanded: bool,
) -> impl RenderSsr + 'a {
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
