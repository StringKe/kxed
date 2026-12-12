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
    let popup_role = if is_flat_menu { "menu" } else { "dialog" };
    let heading_id = format!("{}-heading", ids.panel);
    let heading_text = i18n::text(ctx, "fly-apps-heading", &[]);

    let fragment = RenderedFragment::capture(|sink| {
        push_style(sink, crate::sdui::style!(file: "assets/account-menus.css"));
        push_style(sink, crate::sdui::style!(file: "assets/app-switcher.css"));

        sink.buf.push_static(
            "<div class=\"kxed-fly-app-switcher\" data-livecell-key=\"fly-app-switcher\" data-kxed-switcher-mode=\"",
        );
        sink.buf.push_static(resolved.as_str());
        sink.buf.push_static(
            "\" data-kxed-switcher-open=\"false\" x-data=\"kxedAppSwitcher()\" x-bind:data-kxed-switcher-open=\"openAttr\" x-on:click.outside=\"close()\" x-on:keydown.escape=\"escape($event)\">",
        );

        // Trigger button
        sink.buf.push_static("<button type=\"button\" id=\"");
        sink.buf.push_attr_escaped(&ids.trigger);
        sink.buf.push_static("\" class=\"kxed-fly-app-switcher-trigger\" aria-haspopup=\"");
        sink.buf.push_static(popup_role);
        sink.buf.push_static("\" aria-controls=\"");
        sink.buf.push_attr_escaped(&ids.panel);
        sink.buf.push_static("\" aria-expanded=\"false\" aria-label=\"");
        sink.buf.push_attr_escaped(&format!("{switch_label}: {}", current.name()));
        sink.buf.push_static(
            "\" x-ref=\"trigger\" x-bind:aria-expanded=\"openAttr\" x-on:click=\"toggle()\" x-on:keydown.arrow-down.prevent=\"openAt(false)\" x-on:keydown.arrow-up.prevent=\"openAt(true)\">",
        );
        render_leading(current, sink);
        sink.buf
            .push_static("<span class=\"kxed-fly-app-switcher-label\">");
        sink.buf.push_escaped(current.name());
        sink.buf.push_static("</span></button>");

        // Panel
        sink.buf.push_static("<div id=\"");
        sink.buf.push_attr_escaped(&ids.panel);
        sink.buf.push_static("\" class=\"kxed-fly-app-switcher-panel\" role=\"");
        sink.buf.push_static(popup_role);
        sink.buf.push_static("\" aria-labelledby=\"");
        sink.buf.push_attr_escaped(&heading_id);
        sink.buf.push_static(
            "\" tabindex=\"-1\" x-ref=\"panel\" x-show=\"open\" x-cloak=\"\" x-on:keydown=\"panelKey($event)\"",
        );
        for (name, value) in DROPDOWN_TRANSITION {
            sink.buf.push_static(" ");
            sink.buf.push_raw(name);
            sink.buf.push_static("=\"");
            sink.buf.push_attr_escaped(value);
            sink.buf.push_static("\"");
        }
        sink.buf.push_static(">");

        if resolved.searchable() {
            render_search(ctx, sink);
        }

        sink.buf
            .push_static("<div class=\"kxed-fly-app-switcher-body\">");
        if tree.has_categories {
            render_heading(&heading_id, &heading_text, sink);
            for section in &tree.categories {
                render_category(ctx, section, is_flat_menu, sink);
            }
        } else {
            sink.buf.push_static(
                "<div class=\"kxed-fly-app-switcher-group\" role=\"group\" aria-labelledby=\"",
            );
            sink.buf.push_attr_escaped(&heading_id);
            sink.buf.push_static("\">");
            render_heading(&heading_id, &heading_text, sink);
            if let Some(cat) = tree.categories.first() {
                render_entries(&cat.entries, is_flat_menu, sink);
            }
            sink.buf.push_static("</div>");
        }
        sink.buf.push_static("</div>");

        if resolved.searchable() {
            let empty_text = i18n::text(ctx, "fly-apps-no-match", &[]);
            sink.buf.push_static(
                "<p class=\"kxed-fly-app-switcher-empty\" role=\"status\" x-show=\"empty\" x-cloak=\"\">",
            );
            sink.buf.push_escaped(&empty_text);
            sink.buf.push_static("</p>");
        }

        render_launcher_footer(ctx, launcher_url, sink);

        sink.buf.push_static("</div></div>");
    });

    Some(fragment.into_node())
}

fn render_heading(heading_id: &str, heading_text: &str, sink: &mut RenderSink<'_>) {
    sink.buf.push_static("<p id=\"");
    sink.buf.push_attr_escaped(heading_id);
    sink.buf
        .push_static("\" class=\"kxed-fly-app-switcher-heading\" role=\"presentation\">");
    sink.buf.push_escaped(heading_text);
    sink.buf.push_static("</p>");
}

fn render_search(ctx: &RenderCtx<'_>, sink: &mut RenderSink<'_>) {
    let placeholder = i18n::text(ctx, "fly-apps-search-placeholder", &[]);
    let label = i18n::text(ctx, "fly-apps-search-label", &[]);
    let clear = i18n::text(ctx, "fly-apps-search-clear", &[]);

    sink.buf.push_static(
        "<div class=\"kxed-fly-app-switcher-search\"><span class=\"kxed-fly-app-switcher-search-icon\" aria-hidden=\"true\">",
    );
    icons::search().render_to(sink);
    sink.buf.push_static(
        "</span><input type=\"search\" class=\"kxed-fly-app-switcher-search-input\" placeholder=\"",
    );
    sink.buf.push_attr_escaped(&placeholder);
    sink.buf.push_static("\" aria-label=\"");
    sink.buf.push_attr_escaped(&label);
    sink.buf.push_static(
        "\" autocomplete=\"off\" spellcheck=\"false\" x-ref=\"search\" x-model=\"query\" x-on:input=\"onSearch()\"><button type=\"button\" class=\"kxed-fly-app-switcher-search-clear\" aria-label=\"",
    );
    sink.buf.push_attr_escaped(&clear);
    sink.buf
        .push_static("\" x-show=\"hasQuery\" x-cloak=\"\" x-on:click=\"clearSearch()\">");
    icons::x().render_to(sink);
    sink.buf.push_static("</button></div>");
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
    sink.buf
        .push_static("<div class=\"kxed-fly-app-switcher-footer\"><a href=\"");
    sink.buf.push_attr_escaped(url);
    sink.buf.push_static(
        "\" class=\"kxed-fly-app-switcher-launcher\" data-livecell-external=\"true\"><span class=\"kxed-fly-app-switcher-launcher-icon\" aria-hidden=\"true\">",
    );
    icons::app_launcher().render_to(sink);
    sink.buf
        .push_static("</span><span class=\"kxed-fly-app-switcher-launcher-label\">");
    sink.buf.push_escaped(&label);
    sink.buf.push_static(
        "</span><span class=\"kxed-fly-app-switcher-launcher-arrow\" aria-hidden=\"true\">→</span></a></div>",
    );
}
