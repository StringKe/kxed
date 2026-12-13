mod items;

use super::tree::build_tree;
use super::{resolve_mode, AppLink, AppSwitcherMode, ResolvedMode};
use crate::fly::i18n;
use crate::fly::panel::hook_runtime::RenderedFragment;
use crate::sdui::account::dropdown::DropdownIds;
use crate::sdui::icons;
use crate::sdui::overlay::DROPDOWN_TRANSITION;
use crate::sdui::{push_style, RenderCtx, RenderSink, RenderSsr, SchemaNode};
use items::{render_category, render_entries, render_leading};
use kxed_view::{view, AttrBag, Lazy};

pub(super) fn render(
    ctx: &RenderCtx<'_>,
    apps: &[AppLink],
    mode: AppSwitcherMode,
    launcher_url: Option<&str>,
) -> Option<SchemaNode> {
    if apps.len() <= 1 {
        return None;
    }
    let current = apps.iter().find(|app| app.is_active()).unwrap_or(&apps[0]);
    let tree = build_tree(apps);
    let resolved = resolve_mode(mode, apps, tree.has_folders);
    let is_flat_menu = resolved == ResolvedMode::Menu && !tree.has_folders;

    let ids = DropdownIds::new("kxed-fly-app-switcher", "fly-apps");
    let switch_label = i18n::text(ctx, "fly-apps-switch", &[]);
    let trigger_aria_label = format!("{switch_label}: {}", current.name());
    let popup_role = if is_flat_menu { "menu" } else { "dialog" };
    let heading_id = format!("{}-heading", ids.panel);
    let heading_text = i18n::text(ctx, "fly-apps-heading", &[]);
    let empty_text = resolved
        .searchable()
        .then(|| i18n::text(ctx, "fly-apps-no-match", &[]));
    let mut transition_attrs = AttrBag::new();
    for (name, value) in DROPDOWN_TRANSITION {
        transition_attrs = transition_attrs.attr(name, value);
    }

    let tree = &tree;
    let heading_id = heading_id.as_str();
    let heading_text = heading_text.as_str();
    let empty_text = empty_text.as_deref();
    let trigger_aria_label = trigger_aria_label.as_str();
    let transition_attrs = &transition_attrs;

    let fragment = RenderedFragment::capture(|sink| {
        crate::sdui::bundles::push_sdui_components(sink);
        push_style(sink, crate::sdui::style!(file: "assets/account-menus.css"));
        push_style(sink, crate::sdui::style!(file: "assets/app-switcher.css"));

        sink.render(view! {
            <div
                class="kxed-fly-app-switcher"
                data-livecell-key="fly-app-switcher"
                data-kxed-switcher-mode={resolved.as_str()}
                data-kxed-switcher-open="false"
                x-data="kxedAppSwitcher()"
                x-bind:data-kxed-switcher-open="openAttr"
                x-on:click.outside="close()"
                x-on:keydown.escape="escape($event)"
            >
                <button
                    type="button"
                    id=&ids.trigger
                    class="kxed-fly-app-switcher-trigger"
                    aria-haspopup=popup_role
                    aria-controls=&ids.panel
                    aria-expanded="false"
                    aria-label=trigger_aria_label
                    x-ref="trigger"
                    x-bind:aria-expanded="openAttr"
                    x-on:click="toggle()"
                    x-on:keydown.arrow-down.prevent="openAt(false)"
                    x-on:keydown.arrow-up.prevent="openAt(true)"
                >
                    {Lazy::new(|s: &mut RenderSink<'_>| render_leading(current, s))}
                    <span class="kxed-fly-app-switcher-label">{current.name()}</span>
                </button>
                <div
                    id=&ids.panel
                    class="kxed-fly-app-switcher-panel"
                    role=popup_role
                    aria-labelledby=heading_id
                    tabindex="-1"
                    x-ref="panel"
                    x-show="open"
                    x-cloak=""
                    x-on:keydown="panelKey($event)"
                    ..transition_attrs
                >
                    @if resolved.searchable() {
                        {Lazy::new(|s: &mut RenderSink<'_>| render_search(ctx, s))}
                    }
                    <div class="kxed-fly-app-switcher-body">
                        @if tree.has_categories {
                            {Lazy::new(|s: &mut RenderSink<'_>| {
                                render_heading(heading_id, heading_text, s);
                                for section in &tree.categories {
                                    render_category(ctx, section, is_flat_menu, s);
                                }
                            })}
                        } else {
                            <div
                                class="kxed-fly-app-switcher-group"
                                role="group"
                                aria-labelledby=heading_id
                            >
                                {Lazy::new(|s: &mut RenderSink<'_>| {
                                    render_heading(heading_id, heading_text, s);
                                    if let Some(cat) = tree.categories.first() {
                                        render_entries(&cat.entries, is_flat_menu, s);
                                    }
                                })}
                            </div>
                        }
                    </div>
                    @if let Some(empty_text) = empty_text {
                        <p
                            class="kxed-fly-app-switcher-empty"
                            role="status"
                            x-show="empty"
                            x-cloak=""
                        >
                            {empty_text}
                        </p>
                    }
                    {Lazy::new(|s: &mut RenderSink<'_>| render_launcher_footer(ctx, launcher_url, s))}
                </div>
            </div>
        });
    });

    Some(fragment.into_node())
}

fn render_heading(heading_id: &str, heading_text: &str, sink: &mut RenderSink<'_>) {
    sink.render(view! {
        <p id=heading_id class="kxed-fly-app-switcher-heading" role="presentation">
            {heading_text}
        </p>
    });
}

fn render_search(ctx: &RenderCtx<'_>, sink: &mut RenderSink<'_>) {
    let placeholder = i18n::text(ctx, "fly-apps-search-placeholder", &[]);
    let label = i18n::text(ctx, "fly-apps-search-label", &[]);
    let clear = i18n::text(ctx, "fly-apps-search-clear", &[]);

    sink.render(view! {
        <div class="kxed-fly-app-switcher-search">
            <span class="kxed-fly-app-switcher-search-icon" aria-hidden="true">
                {Lazy::new(|s: &mut RenderSink<'_>| icons::search().render_to(s))}
            </span>
            <input
                type="search"
                class="kxed-fly-app-switcher-search-input"
                placeholder=&placeholder
                aria-label=&label
                autocomplete="off"
                spellcheck="false"
                x-ref="search"
                x-model="query"
                x-on:input="onSearch()"
            >
            <button
                type="button"
                class="kxed-fly-app-switcher-search-clear"
                aria-label=&clear
                x-show="hasQuery"
                x-cloak=""
                x-on:click="clearSearch()"
            >
                {Lazy::new(|s: &mut RenderSink<'_>| icons::x().render_to(s))}
            </button>
        </div>
    });
}

fn render_launcher_footer(
    ctx: &RenderCtx<'_>,
    launcher_url: Option<&str>,
    sink: &mut RenderSink<'_>,
) {
    let Some(url) = launcher_url.map(str::trim) else {
        return;
    };
    if url.is_empty() || !crate::sdui::url::is_safe_href(url) {
        return;
    }
    let label = i18n::text(ctx, "fly-app-launcher-open", &[]);
    sink.render(view! {
        <div class="kxed-fly-app-switcher-footer">
            <a
                href=url
                class="kxed-fly-app-switcher-launcher"
                data-livecell-external="true"
            >
                <span class="kxed-fly-app-switcher-launcher-icon" aria-hidden="true">
                    {Lazy::new(|s: &mut RenderSink<'_>| icons::app_launcher().render_to(s))}
                </span>
                <span class="kxed-fly-app-switcher-launcher-label">{&label}</span>
                <span class="kxed-fly-app-switcher-launcher-arrow" aria-hidden="true">"→"</span>
            </a>
        </div>
    });
}
