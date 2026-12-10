use super::tree::{build_tree, AppFolder, CategoryEntry, CategorySection};
use super::{resolve_mode, AppLink, AppSwitcherMode, ResolvedMode};
use crate::fly::i18n;
use crate::sdui::account::dropdown::DropdownIds;
use crate::sdui::elements::{
    HtmlA, HtmlButton, HtmlDiv, HtmlInput, HtmlP, HtmlSection, HtmlSpan, ToHtml,
};
use crate::sdui::icons;
use crate::sdui::overlay::DROPDOWN_TRANSITION;
use crate::sdui::{Assets, Html, RenderCtx};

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

fn render_category(ctx: &RenderCtx<'_>, section: &CategorySection<'_>, is_flat_menu: bool) -> Html {
    let title = section
        .name
        .map(str::to_owned)
        .unwrap_or_else(|| i18n::text(ctx, "fly-apps-uncategorized", &[]));
    let header = HtmlDiv::new()
        .class("kxed-fly-app-category-header")
        .child(
            HtmlSpan::new()
                .class("kxed-fly-app-category-title")
                .child(Html::text(&title)),
        )
        .child(
            HtmlSpan::new()
                .class("kxed-fly-app-category-count")
                .aria("hidden", "true")
                .child(Html::text(&section.total_items.to_string())),
        );
    HtmlSection::new()
        .class("kxed-fly-app-category")
        .data("kxed-app-category", "")
        .child(header)
        .child(
            HtmlDiv::new()
                .class("kxed-fly-app-switcher-group")
                .child(render_entries(&section.entries, is_flat_menu)),
        )
        .to_html()
}

fn render_entries(entries: &[CategoryEntry<'_>], is_flat_menu: bool) -> Html {
    Html::fragment(entries.iter().map(|entry| match entry {
        CategoryEntry::App(app) => render_item(app, is_flat_menu),
        CategoryEntry::Folder(folder) => render_folder(folder),
    }))
}

fn render_folder(folder: &AppFolder<'_>) -> Html {
    let expanded = if folder.has_active { "true" } else { "false" };
    let body_id = format!("kxed-fly-app-{}", folder.key);
    let trigger = HtmlButton::new()
        .r#type("button")
        .class("kxed-fly-app-folder-trigger")
        .data("kxed-folder-toggle", &folder.key)
        .aria("expanded", expanded)
        .aria("controls", &body_id)
        .attr("x-on:click", "toggleFolder($event)")
        .child(
            HtmlSpan::new()
                .class("kxed-fly-app-folder-icon")
                .aria("hidden", "true")
                .child(icons::folder()),
        )
        .child(
            HtmlSpan::new()
                .class("kxed-fly-app-folder-name")
                .child(Html::text(folder.name)),
        )
        .child(
            HtmlSpan::new()
                .class("kxed-fly-app-folder-count")
                .aria("hidden", "true")
                .child(Html::text(&folder.items.len().to_string())),
        );

    let list = HtmlDiv::new()
        .class("kxed-fly-app-folder-list")
        .children(folder.items.iter().map(|app| render_item(app, false)));
    let items_wrap = HtmlDiv::new()
        .class("kxed-fly-app-folder-items")
        .child(list);
    let mut body = HtmlDiv::new()
        .id(&body_id)
        .class("kxed-fly-app-folder-body")
        .role("region")
        .aria("label", folder.name)
        .child(items_wrap);
    if !folder.has_active {
        body = body.attr("inert", "");
    }

    HtmlDiv::new()
        .class("kxed-fly-app-folder")
        .data("kxed-app-folder", &folder.key)
        .data("kxed-folder-open", expanded)
        .child(trigger)
        .child(body)
        .to_html()
}

fn render_leading(app: &AppLink) -> Html {
    app.icon_html()
        .map(render_icon)
        .unwrap_or_else(|| render_initial(app.name()))
}

fn render_icon(icon: &Html) -> Html {
    HtmlSpan::new()
        .class("kxed-fly-app-icon")
        .aria("hidden", "true")
        .child(icon.clone())
        .to_html()
}

fn render_initial(name: &str) -> Html {
    let initial: String = name
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    HtmlSpan::new()
        .class("kxed-fly-app-badge")
        .aria("hidden", "true")
        .child(Html::text(&initial))
        .to_html()
}

fn search_haystack(app: &AppLink) -> String {
    [
        Some(app.name()),
        app.slug_text(),
        app.category_text(),
        app.parent_text(),
        app.description_text(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ")
    .to_lowercase()
}

fn render_item(app: &AppLink, is_flat_menu: bool) -> Html {
    let classes = if app.is_active() {
        "kxed-fly-app-item kxed-fly-app-current"
    } else {
        "kxed-fly-app-item"
    };
    let mut text = HtmlSpan::new().class("kxed-fly-app-meta").child(
        HtmlSpan::new()
            .class("kxed-fly-app-name")
            .child(Html::text(app.name())),
    );
    if let Some(description) = app.description_text().filter(|d| !d.is_empty()) {
        text = text.child(
            HtmlSpan::new()
                .class("kxed-fly-app-description")
                .child(Html::text(description)),
        );
    }
    let body = Html::fragment([render_leading(app), text.to_html()]);
    let haystack = search_haystack(app);
    if !crate::sdui::url::is_safe_href(app.url()) {
        let mut span = HtmlSpan::new()
            .class(classes)
            .data("kxed-app-item", "")
            .data("kxed-app-search", &haystack)
            .aria("disabled", "true")
            .child(body);
        if is_flat_menu {
            span = span.role("menuitem").tabindex(-1);
        }
        return span.to_html();
    }

    let mut link = HtmlA::new()
        .href(app.url())
        .class(classes)
        .data("kxed-app-item", "")
        .data("kxed-app-search", &haystack)
        .child(body);
    if is_flat_menu {
        link = link.role("menuitem").tabindex(-1);
    }
    if app.is_active() {
        link = link.aria("current", "true");
    }
    link.to_html()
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
                            .child(launcher_icon()),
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

fn launcher_icon() -> Html {
    Html::dangerously_from_raw(
        "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"currentColor\" aria-hidden=\"true\"><circle cx=\"5\" cy=\"5\" r=\"1.8\"/><circle cx=\"12\" cy=\"5\" r=\"1.8\"/><circle cx=\"19\" cy=\"5\" r=\"1.8\"/><circle cx=\"5\" cy=\"12\" r=\"1.8\"/><circle cx=\"12\" cy=\"12\" r=\"1.8\"/><circle cx=\"19\" cy=\"12\" r=\"1.8\"/><circle cx=\"5\" cy=\"19\" r=\"1.8\"/><circle cx=\"12\" cy=\"19\" r=\"1.8\"/><circle cx=\"19\" cy=\"19\" r=\"1.8\"/></svg>",
    )
}
