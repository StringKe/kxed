use super::super::tree::{AppFolder, CategoryEntry, CategorySection};
use super::super::AppLink;
use crate::fly::i18n;
use crate::sdui::icons;
use crate::sdui::{PreEscaped, RenderCtx, RenderSink, RenderSsr};
use kxed_view::{view, Lazy};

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
    sink.render(view! {
        <section class="kxed-fly-app-category" data-kxed-app-category="">
            <div class="kxed-fly-app-category-header">
                <span class="kxed-fly-app-category-title">{&title}</span>
                <span class="kxed-fly-app-category-count" aria-hidden="true">
                    {section.total_items}
                </span>
            </div>
            <div class="kxed-fly-app-switcher-group">
                {Lazy::new(|s: &mut RenderSink<'_>| {
                    render_entries(&section.entries, is_flat_menu, s);
                })}
            </div>
        </section>
    });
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

    sink.render(view! {
        <div
            class="kxed-fly-app-folder"
            data-kxed-app-folder=&folder.key
            data-kxed-folder-open=expanded
        >
            <button
                type="button"
                class="kxed-fly-app-folder-trigger"
                data-kxed-folder-toggle=&folder.key
                aria-expanded=expanded
                aria-controls=&body_id
                x-on:click="toggleFolder($event)"
            >
                <span class="kxed-fly-app-folder-icon" aria-hidden="true">
                    {Lazy::new(|s: &mut RenderSink<'_>| icons::folder().render_to(s))}
                </span>
                <span class="kxed-fly-app-folder-name">{folder.name}</span>
                <span class="kxed-fly-app-folder-count" aria-hidden="true">
                    {folder.items.len()}
                </span>
            </button>
            <div
                id=&body_id
                class="kxed-fly-app-folder-body"
                role="region"
                aria-label=folder.name
                inert={!folder.has_active}
            >
                <div class="kxed-fly-app-folder-items">
                    <div class="kxed-fly-app-folder-list">
                        {Lazy::new(|s: &mut RenderSink<'_>| {
                            for app in &folder.items {
                                render_item(app, false, s);
                            }
                        })}
                    </div>
                </div>
            </div>
        </div>
    });
}

pub(super) fn render_leading(app: &AppLink, sink: &mut RenderSink<'_>) {
    match app.icon_html() {
        Some(icon) => render_icon(icon, sink),
        None => render_initial(app.name(), sink),
    }
}

fn render_icon(icon: &PreEscaped<String>, sink: &mut RenderSink<'_>) {
    sink.render(view! {
        <span class="kxed-fly-app-icon" aria-hidden="true">
            {Lazy::new(|s: &mut RenderSink<'_>| icon.render_to(s))}
        </span>
    });
}

fn render_initial(name: &str, sink: &mut RenderSink<'_>) {
    let initial: String = name
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    sink.render(view! {
        <span class="kxed-fly-app-badge" aria-hidden="true">{&initial}</span>
    });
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
    let description = app.description_text().filter(|d| !d.is_empty());
    sink.render(view! {
        {Lazy::new(|s: &mut RenderSink<'_>| render_leading(app, s))}
        <span class="kxed-fly-app-meta">
            <span class="kxed-fly-app-name">{app.name()}</span>
            @if let Some(description) = description {
                <span class="kxed-fly-app-description">{description}</span>
            }
        </span>
    });
}

fn render_item(app: &AppLink, is_flat_menu: bool, sink: &mut RenderSink<'_>) {
    let classes = if app.is_active() {
        "kxed-fly-app-item kxed-fly-app-current"
    } else {
        "kxed-fly-app-item"
    };
    let haystack = search_haystack(app);
    let menu_role = is_flat_menu.then_some("menuitem");
    let menu_tabindex = is_flat_menu.then_some("-1");
    if !crate::sdui::url::is_safe_href(app.url()) {
        sink.render(view! {
            <span
                class=classes
                data-kxed-app-item=""
                data-kxed-app-search=&haystack
                aria-disabled="true"
                role=menu_role
                tabindex=menu_tabindex
            >
                {Lazy::new(|s: &mut RenderSink<'_>| render_item_body(app, s))}
            </span>
        });
        return;
    }

    let aria_current = app.is_active().then_some("true");
    sink.render(view! {
        <a
            href={app.url()}
            class=classes
            data-kxed-app-item=""
            data-kxed-app-search=&haystack
            role=menu_role
            tabindex=menu_tabindex
            aria-current=aria_current
        >
            {Lazy::new(|s: &mut RenderSink<'_>| render_item_body(app, s))}
        </a>
    });
}
