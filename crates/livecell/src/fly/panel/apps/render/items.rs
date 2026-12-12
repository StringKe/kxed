use super::super::tree::{AppFolder, CategoryEntry, CategorySection};
use super::super::AppLink;
use crate::fly::i18n;
use crate::sdui::icons;
use crate::sdui::{PreEscaped, RenderCtx, RenderSink, RenderSsr};

pub(super) fn render_category(
    ctx: &RenderCtx<'_>,
    section: &CategorySection<'_>,
    is_flat_menu: bool,
    sink: &mut RenderSink<'_>,
) {
    let title = section
        .name
        .map(str::to_owned)
        .unwrap_or_else(|| i18n::text(ctx, "fly-apps-uncategorized", &[]));
    sink.buf.push_static(
        "<section class=\"kxed-fly-app-category\" data-kxed-app-category=\"\"><div class=\"kxed-fly-app-category-header\"><span class=\"kxed-fly-app-category-title\">",
    );
    sink.buf.push_escaped(&title);
    sink.buf.push_static(
        "</span><span class=\"kxed-fly-app-category-count\" aria-hidden=\"true\">",
    );
    sink.buf.push_usize(section.total_items);
    sink.buf
        .push_static("</span></div><div class=\"kxed-fly-app-switcher-group\">");
    render_entries(&section.entries, is_flat_menu, sink);
    sink.buf.push_static("</div></section>");
}

pub(super) fn render_entries(
    entries: &[CategoryEntry<'_>],
    is_flat_menu: bool,
    sink: &mut RenderSink<'_>,
) {
    for entry in entries {
        match entry {
            CategoryEntry::App(app) => render_item(app, is_flat_menu, sink),
            CategoryEntry::Folder(folder) => render_folder(folder, sink),
        }
    }
}

fn render_folder(folder: &AppFolder<'_>, sink: &mut RenderSink<'_>) {
    let expanded = if folder.has_active { "true" } else { "false" };
    let body_id = format!("kxed-fly-app-{}", folder.key);

    sink.buf
        .push_static("<div class=\"kxed-fly-app-folder\" data-kxed-app-folder=\"");
    sink.buf.push_attr_escaped(&folder.key);
    sink.buf.push_static("\" data-kxed-folder-open=\"");
    sink.buf.push_static(expanded);
    sink.buf.push_static(
        "\"><button type=\"button\" class=\"kxed-fly-app-folder-trigger\" data-kxed-folder-toggle=\"",
    );
    sink.buf.push_attr_escaped(&folder.key);
    sink.buf.push_static("\" aria-expanded=\"");
    sink.buf.push_static(expanded);
    sink.buf.push_static("\" aria-controls=\"");
    sink.buf.push_attr_escaped(&body_id);
    sink.buf.push_static(
        "\" x-on:click=\"toggleFolder($event)\"><span class=\"kxed-fly-app-folder-icon\" aria-hidden=\"true\">",
    );
    icons::folder().render_to(sink);
    sink.buf
        .push_static("</span><span class=\"kxed-fly-app-folder-name\">");
    sink.buf.push_escaped(folder.name);
    sink.buf.push_static(
        "</span><span class=\"kxed-fly-app-folder-count\" aria-hidden=\"true\">",
    );
    sink.buf.push_usize(folder.items.len());
    sink.buf.push_static("</span></button><div id=\"");
    sink.buf.push_attr_escaped(&body_id);
    sink.buf
        .push_static("\" class=\"kxed-fly-app-folder-body\" role=\"region\" aria-label=\"");
    sink.buf.push_attr_escaped(folder.name);
    sink.buf.push_static("\"");
    if !folder.has_active {
        sink.buf.push_static(" inert=\"\"");
    }
    sink.buf.push_static(
        "><div class=\"kxed-fly-app-folder-items\"><div class=\"kxed-fly-app-folder-list\">",
    );
    for app in &folder.items {
        render_item(app, false, sink);
    }
    sink.buf.push_static("</div></div></div></div>");
}

pub(super) fn render_leading(app: &AppLink, sink: &mut RenderSink<'_>) {
    match app.icon_html() {
        Some(icon) => render_icon(icon, sink),
        None => render_initial(app.name(), sink),
    }
}

fn render_icon(icon: &PreEscaped<String>, sink: &mut RenderSink<'_>) {
    sink.buf
        .push_static("<span class=\"kxed-fly-app-icon\" aria-hidden=\"true\">");
    icon.render_to(sink);
    sink.buf.push_static("</span>");
}

fn render_initial(name: &str, sink: &mut RenderSink<'_>) {
    let initial: String = name
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    sink.buf
        .push_static("<span class=\"kxed-fly-app-badge\" aria-hidden=\"true\">");
    sink.buf.push_escaped(&initial);
    sink.buf.push_static("</span>");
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

fn render_item_body(app: &AppLink, sink: &mut RenderSink<'_>) {
    render_leading(app, sink);
    sink.buf
        .push_static("<span class=\"kxed-fly-app-meta\"><span class=\"kxed-fly-app-name\">");
    sink.buf.push_escaped(app.name());
    sink.buf.push_static("</span>");
    if let Some(description) = app.description_text().filter(|d| !d.is_empty()) {
        sink.buf
            .push_static("<span class=\"kxed-fly-app-description\">");
        sink.buf.push_escaped(description);
        sink.buf.push_static("</span>");
    }
    sink.buf.push_static("</span>");
}

fn render_item(app: &AppLink, is_flat_menu: bool, sink: &mut RenderSink<'_>) {
    let classes = if app.is_active() {
        "kxed-fly-app-item kxed-fly-app-current"
    } else {
        "kxed-fly-app-item"
    };
    let haystack = search_haystack(app);
    if !crate::sdui::url::is_safe_href(app.url()) {
        sink.buf.push_static("<span class=\"");
        sink.buf.push_static(classes);
        sink.buf
            .push_static("\" data-kxed-app-item=\"\" data-kxed-app-search=\"");
        sink.buf.push_attr_escaped(&haystack);
        sink.buf.push_static("\" aria-disabled=\"true\"");
        if is_flat_menu {
            sink.buf.push_static(" role=\"menuitem\" tabindex=\"-1\"");
        }
        sink.buf.push_static(">");
        render_item_body(app, sink);
        sink.buf.push_static("</span>");
        return;
    }

    sink.buf.push_static("<a href=\"");
    sink.buf.push_attr_escaped(app.url());
    sink.buf.push_static("\" class=\"");
    sink.buf.push_static(classes);
    sink.buf
        .push_static("\" data-kxed-app-item=\"\" data-kxed-app-search=\"");
    sink.buf.push_attr_escaped(&haystack);
    sink.buf.push_static("\"");
    if is_flat_menu {
        sink.buf.push_static(" role=\"menuitem\" tabindex=\"-1\"");
    }
    if app.is_active() {
        sink.buf.push_static(" aria-current=\"true\"");
    }
    sink.buf.push_static(">");
    render_item_body(app, sink);
    sink.buf.push_static("</a>");
}
