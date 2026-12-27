mod items;

use super::tree::build_tree;
use super::{AppLink, AppSwitcherMode, ResolvedMode, resolve_mode};
use crate::fly::i18n;
use crate::fly::panel::hook_runtime::RenderedFragment;
use crate::sdui::account::dropdown::DropdownIds;
use crate::sdui::icons;
use crate::sdui::overlay::DROPDOWN_TRANSITION;
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{AttrBagExt, Brand, RenderCtx, RenderSink, SchemaNode, push_style};
use items::{render_category, render_entries, render_leading};
use kxed_view::{AttrBag, Lazy, View, view};

pub(super) fn render(
    ctx: &RenderCtx<'_>,
    brand: &Brand,
    apps: &[AppLink],
    mode: AppSwitcherMode,
    launcher_url: Option<&str>,
) -> Option<SchemaNode> {
    if apps.len() <= 1 {
        return None;
    }
    // 清单里没登记本应用时用面板自己的品牌，不能拿别的应用顶替。
    let active = apps.iter().find(|app| app.is_active());
    let own;
    let current = match active {
        Some(app) => app,
        None => {
            own = brand_link(ctx, brand);
            &own
        }
    };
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
        if active.is_none() {
            push_style(sink, crate::sdui::style!(file: "assets/panel-brand.css"));
        }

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
                x-on:focusout="focusLeave($event)"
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
                    {render_leading(current)}
                    <span class="kxed-fly-app-switcher-label">{current.name()}</span>
                    <span class="kxed-fly-app-switcher-selector" aria-hidden="true">{icons::chevrons_up_down()}</span>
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
                        {render_search(ctx)}
                    }
                    <div class="kxed-fly-app-switcher-body">
                        @if tree.has_categories {
                            {Lazy::new(|s: &mut RenderSink<'_>| {
                                s.render(render_heading(heading_id, heading_text));
                                for section in &tree.categories {
                                    s.render(render_category(ctx, section, is_flat_menu));
                                }
                            })}
                        } else {
                            <div
                                class="kxed-fly-app-switcher-group"
                                role="group"
                                aria-labelledby=heading_id
                            >
                                {Lazy::new(|s: &mut RenderSink<'_>| {
                                    s.render(render_heading(heading_id, heading_text));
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
                    {render_launcher_footer(ctx, launcher_url)}
                </div>
            </div>
        });
    });

    Some(fragment.into_node())
}

fn brand_link(ctx: &RenderCtx<'_>, brand: &Brand) -> AppLink {
    let ctx = ClosureCtx::empty().with_language(ctx.locale(), ctx.catalog());
    let link = AppLink::new(brand.name_text(&ctx), "");
    match brand.logo_html(&ctx) {
        Some(logo) => link.icon(logo),
        None => link,
    }
}

fn render_heading<'a>(heading_id: &'a str, heading_text: &'a str) -> impl View + 'a {
    view! {
        <p id=heading_id class="kxed-fly-app-switcher-heading" role="presentation">
            {heading_text}
        </p>
    }
}

fn render_search(ctx: &RenderCtx<'_>) -> impl View {
    let placeholder = i18n::text(ctx, "fly-apps-search-placeholder", &[]);
    let label = i18n::text(ctx, "fly-apps-search-label", &[]);
    let clear = i18n::text(ctx, "fly-apps-search-clear", &[]);

    view! {
        <div class="kxed-fly-app-switcher-search">
            <span class="kxed-fly-app-switcher-search-icon" aria-hidden="true">
                {icons::search()}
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
            {crate::sdui::close_button(
                clear.as_str(),
                crate::sdui::Size::Xs,
                crate::sdui::CloseVariant::Transparent,
                AttrBag::new()
                    .class("kxed-fly-app-switcher-search-clear")
                    .attr("x-show", "hasQuery")
                    .attr("x-cloak", "")
                    .attr("x-on:click", "clearSearch()"),
            )}
        </div>
    }
}

fn render_launcher_footer<'a>(
    ctx: &RenderCtx<'_>,
    launcher_url: Option<&'a str>,
) -> Option<impl View + 'a> {
    let url = launcher_url?.trim();
    if url.is_empty() || !crate::sdui::url::is_safe_href(url) {
        return None;
    }
    let label = i18n::text(ctx, "fly-workspace-open", &[]);
    Some(view! {
        <div class="kxed-fly-app-switcher-footer">
            <a
                href=url
                class="kxed-fly-app-switcher-launcher"
                data-livecell-external="true"
            >
                <span class="kxed-fly-app-switcher-launcher-icon" aria-hidden="true">
                    {icons::grid()}
                </span>
                <span class="kxed-fly-app-switcher-launcher-label">{&label}</span>
                <span class="kxed-fly-app-switcher-launcher-arrow" aria-hidden="true">{icons::arrow_right()}</span>
            </a>
        </div>
    })
}
