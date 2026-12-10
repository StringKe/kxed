mod items;

use super::tree::build_tree;
use super::{resolve_mode, AppLink, AppSwitcherMode, ResolvedMode};
use crate::fly::i18n;
use crate::sdui::account::dropdown::DropdownIds;
use crate::sdui::elements::{HtmlA, HtmlButton, HtmlDiv, HtmlInput, HtmlP, HtmlSpan, ToHtml};
use crate::sdui::icons;
use crate::sdui::overlay::DROPDOWN_TRANSITION;
use crate::sdui::{Assets, Html, RenderCtx};
use items::{render_category, render_entries, render_leading};

pub(super) fn render(
    ctx: &RenderCtx<'_>,
    apps: &[AppLink],
    mode: AppSwitcherMode,
    launcher_url: Option<&str>,
) -> Option<Html> {
    if apps.len() <= 1 {
        return None;
    }
    let current = apps.iter().find(|app| app.is_active()).unwrap_or(&apps[0]);
    let tree = build_tree(apps);
    let resolved = resolve_mode(mode, apps, tree.has_folders);
    let is_flat_menu = resolved == ResolvedMode::Menu && !tree.has_folders;

    let ids = DropdownIds::new("kxed-fly-app-switcher", "fly-apps");
    let switch_label = i18n::text(ctx, "fly-apps-switch", &[]);
    let leading = render_leading(current);
    let popup_role = if is_flat_menu { "menu" } else { "dialog" };

    let trigger = HtmlButton::new()
        .r#type("button")
        .id(&ids.trigger)
        .class("kxed-fly-app-switcher-trigger")
        .aria("haspopup", popup_role)
        .aria("controls", &ids.panel)
        .aria("expanded", "false")
        .aria("label", format!("{switch_label}: {}", current.name()))
        .attr("x-ref", "trigger")
        .attr("x-bind:aria-expanded", "openAttr")
        .attr("x-on:click", "toggle()")
        .attr("x-on:keydown.arrow-down.prevent", "openAt(false)")
        .attr("x-on:keydown.arrow-up.prevent", "openAt(true)")
        .child(leading)
        .child(
            HtmlSpan::new()
                .class("kxed-fly-app-switcher-label")
                .child(Html::text(current.name())),
        )
        .to_html();

    let heading_id = format!("{}-heading", ids.panel);
    let heading = HtmlP::new()
        .id(&heading_id)
        .class("kxed-fly-app-switcher-heading")
        .role("presentation")
        .child(Html::text(&i18n::text(ctx, "fly-apps-heading", &[])));

    let mut panel = HtmlDiv::new()
        .id(&ids.panel)
        .class("kxed-fly-app-switcher-panel")
        .role(popup_role)
        .aria("labelledby", &heading_id)
        .tabindex(-1)
        .attr("x-ref", "panel")
        .attr("x-show", "open")
        .attr("x-cloak", "")
        .attr("x-on:keydown", "panelKey($event)");
    for (name, value) in DROPDOWN_TRANSITION {
        panel = panel.attr(name, value);
    }

    if resolved.searchable() {
        panel = panel.child(render_search(ctx));
    }

    let body = if tree.has_categories {
        HtmlDiv::new()
            .class("kxed-fly-app-switcher-body")
            .child(heading)
            .children(
                tree.categories
                    .iter()
                    .map(|s| render_category(ctx, s, is_flat_menu)),
            )
            .to_html()
    } else {
        let entries = tree
            .categories
            .first()
            .map(|cat| render_entries(&cat.entries, is_flat_menu))
            .unwrap_or_default();
        HtmlDiv::new()
            .class("kxed-fly-app-switcher-body")
            .child(
                HtmlDiv::new()
                    .class("kxed-fly-app-switcher-group")
                    .role("group")
                    .aria("labelledby", &heading_id)
                    .child(heading)
                    .child(entries),
            )
            .to_html()
    };
    panel = panel.child(body);

    if resolved.searchable() {
        panel = panel.child(
            HtmlP::new()
                .class("kxed-fly-app-switcher-empty")
                .role("status")
                .attr("x-show", "empty")
                .attr("x-cloak", "")
                .child(Html::text(&i18n::text(ctx, "fly-apps-no-match", &[]))),
        );
    }

    if let Some(footer) = render_launcher_footer(ctx, launcher_url) {
        panel = panel.child(footer);
    }

    let assets = Assets::default().styles([
        crate::sdui::style!(file: "assets/account-menus.css"),
        crate::sdui::style!(file: "assets/app-switcher.css"),
    ]);

    Some(
        HtmlDiv::new()
            .class("kxed-fly-app-switcher")
            .data("livecell-key", "fly-app-switcher")
            .data("kxed-switcher-mode", resolved.as_str())
            .data("kxed-switcher-open", "false")
            .attr("x-data", "kxedAppSwitcher()")
            .attr("x-bind:data-kxed-switcher-open", "openAttr")
            .attr("x-on:click.outside", "close()")
            .attr("x-on:keydown.escape", "escape($event)")
            .child(trigger)
            .child(panel)
            .to_html()
            .with_assets(&assets),
    )
}

fn render_search(ctx: &RenderCtx<'_>) -> Html {
    let placeholder = i18n::text(ctx, "fly-apps-search-placeholder", &[]);
    let label = i18n::text(ctx, "fly-apps-search-label", &[]);
    let clear = i18n::text(ctx, "fly-apps-search-clear", &[]);
    HtmlDiv::new()
        .class("kxed-fly-app-switcher-search")
        .child(
            HtmlSpan::new()
                .class("kxed-fly-app-switcher-search-icon")
                .aria("hidden", "true")
                .child(icons::search()),
        )
        .child(
            HtmlInput::new()
                .r#type("search")
                .class("kxed-fly-app-switcher-search-input")
                .placeholder(&placeholder)
                .aria("label", &label)
                .autocomplete("off")
                .attr("spellcheck", "false")
                .attr("x-ref", "search")
                .attr("x-model", "query")
                .attr("x-on:input", "onSearch()"),
        )
        .child(
            HtmlButton::new()
                .r#type("button")
                .class("kxed-fly-app-switcher-search-clear")
                .aria("label", &clear)
                .attr("x-show", "hasQuery")
                .attr("x-cloak", "")
                .attr("x-on:click", "clearSearch()")
                .child(icons::x()),
        )
        .to_html()
}

fn render_launcher_footer(ctx: &RenderCtx<'_>, launcher_url: Option<&str>) -> Option<Html> {
    let url = launcher_url?.trim();
    if url.is_empty() || !crate::sdui::url::is_safe_href(url) {
        return None;
    }
    let label = i18n::text(ctx, "fly-app-launcher-open", &[]);
    Some(
        HtmlDiv::new()
            .class("kxed-fly-app-switcher-footer")
            .child(
                HtmlA::new()
                    .href(url)
                    .class("kxed-fly-app-switcher-launcher")
                    .data("livecell-external", "true")
                    .child(
                        HtmlSpan::new()
                            .class("kxed-fly-app-switcher-launcher-icon")
                            .aria("hidden", "true")
                            .child(icons::app_launcher()),
                    )
                    .child(
                        HtmlSpan::new()
                            .class("kxed-fly-app-switcher-launcher-label")
                            .child(Html::text(&label)),
                    )
                    .child(
                        HtmlSpan::new()
                            .class("kxed-fly-app-switcher-launcher-arrow")
                            .aria("hidden", "true")
                            .child(Html::text("→")),
                    ),
            )
            .to_html(),
    )
}
