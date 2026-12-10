use super::super::tree::{AppFolder, CategoryEntry, CategorySection};
use super::super::AppLink;
use crate::fly::i18n;
use crate::sdui::elements::{HtmlA, HtmlButton, HtmlDiv, HtmlSection, HtmlSpan, ToHtml};
use crate::sdui::icons;
use crate::sdui::{Html, RenderCtx};

pub(super) fn render_category(
    ctx: &RenderCtx<'_>,
    section: &CategorySection<'_>,
    is_flat_menu: bool,
) -> Html {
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

pub(super) fn render_entries(entries: &[CategoryEntry<'_>], is_flat_menu: bool) -> Html {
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

pub(super) fn render_leading(app: &AppLink) -> Html {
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
