//! 顶部单行筛选栏：和搜索框、列设置同在工具条一行，基础筛选常显，次高频筛选与业务高级搜索共用一个右侧抽屉。

use super::query_drawer::{drawer_scope_attrs, write_scope_state};
use super::{
    FilterArea, filter_advanced_style, filter_layout_style, modal, write_action_button,
    write_field, write_hinted_field, write_submit_button,
};
use crate::sdui::icons;
use crate::sdui::overlay::drawer_field;
use crate::sdui::schema::{ElementKind, Variant};
use crate::sdui::table::filter::{AdvancedSearch, AdvancedSearchPresentation, TableFilter};
use crate::sdui::table::state::FILTER_RESET;
use crate::sdui::value::boolean_state;
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, push_style};

const PANEL_REF: &str = "kxedDrawerPanel";
const TRIGGER_REF: &str = "kxedDrawerTrigger";

const DRAWER_TRANSITION: [(&str, &str); 4] = [
    ("x-transition:enter", "kxed-bar-drawer-enter"),
    ("x-transition:enter-start", "kxed-bar-drawer-enter-start"),
    ("x-transition:leave", "kxed-bar-drawer-leave"),
    ("x-transition:leave-end", "kxed-bar-drawer-leave-end"),
];

fn drawer_shown(attrs: AttrBag, open: bool) -> AttrBag {
    let attrs = attrs.attr("x-show", "kxedOpen()");
    let attrs = if open {
        attrs
    } else {
        attrs.attr("x-cloak", "")
    };
    DRAWER_TRANSITION
        .into_iter()
        .fold(attrs, |attrs, (name, value)| attrs.attr(name, value))
}

fn drawer_open(area: &FilterArea<'_>) -> bool {
    let path = drawer_field(&format!("{}-filters", area.state.table()));
    boolean_state(area.ctx.get(&path)).unwrap_or(false)
}

pub(crate) fn render(area: &FilterArea<'_>, sink: &mut RenderSink<'_>) -> bool {
    if area.filters.is_empty() && !area.show_advanced_modal() {
        return false;
    }
    crate::sdui::bundles::push_sdui_components(sink);
    push_style(sink, filter_layout_style());
    push_style(sink, filter_advanced_style());

    let explicit_advanced = area.has_explicit_advanced();
    let basic_filters: Vec<&dyn TableFilter> = area
        .filters
        .iter()
        .filter(|f| !explicit_advanced || !f.is_advanced())
        .map(|f| &**f)
        .collect();
    let advanced_filters: Vec<&dyn TableFilter> = if explicit_advanced {
        area.filters
            .iter()
            .filter(|f| f.is_advanced())
            .map(|f| &**f)
            .collect()
    } else {
        Vec::new()
    };
    // 同时有 `.advanced(..)` 筛选和业务高级搜索时并成一个入口、一个面板，筛选排在业务表单前面。
    let merged = area
        .advanced_search
        .filter(|search| !search.is_empty())
        .filter(|search| search.current_presentation() != AdvancedSearchPresentation::Inline);
    let has_drawer = !advanced_filters.is_empty() && merged.is_none();
    let mut scope = AttrBag::new().class("kxed-bar-filter-scope");
    if has_drawer {
        scope = drawer_scope_attrs(area, scope, None);
    }
    let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        if has_drawer {
            write_scope_state(area, s);
        }
        write_bar(
            area,
            &basic_filters,
            &advanced_filters,
            has_drawer,
            merged,
            s,
        );
        if has_drawer {
            write_drawer(area, &advanced_filters, s);
        }
    });
    sink.render(crate::view! {
        <div ..&scope>{&body}</div>
    });
    true
}

fn write_bar(
    area: &FilterArea<'_>,
    basic_filters: &[&dyn TableFilter],
    advanced_filters: &[&dyn TableFilter],
    has_drawer: bool,
    merged: Option<&AdvancedSearch>,
    sink: &mut RenderSink<'_>,
) {
    let bar_id = area.id("bar-filter");
    let mut bar_attrs = AttrBag::new()
        .id(&bar_id)
        .class("kxed-bar-filter")
        .role("search")
        .aria("label", area.text(&area.texts.label))
        .data("kxed-filter-form", "")
        .data("livecell-key", format!("bar-filter:{}", area.state.table()));
    if let Some(cols) = area.columns.filter(|c| *c > 0) {
        bar_attrs = bar_attrs.data("columns", cols.to_string());
    }
    let adv_active = advanced_filters
        .iter()
        .filter(|f| f.summary(&area.prepared(**f)).is_some())
        .count();
    let fields_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        for filter in basic_filters {
            let prepared = area.prepared(*filter).drafting().label_as_placeholder();
            let label = filter.label(&area.ctx);
            let hint = filter.placeholder_hint(&area.ctx);
            let control = |inner: &mut RenderSink<'_>| filter.control(&prepared, inner);
            write_hinted_field(&label, hint.as_deref(), control, s);
        }
    });
    // 没有基础筛选时栏里只剩高级入口，「重置」「查询」在抽屉底部。
    let has_fields = !basic_filters.is_empty();
    let actions_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        if has_fields {
            write_action_button(area, &area.text(&area.texts.reset), FILTER_RESET, false, s);
            write_submit_button(area, &area.text(&area.texts.submit), s);
        }
        if has_drawer {
            write_drawer_trigger(area, adv_active, s);
        }
        if let Some(search) = merged {
            modal::render_with(area, search, advanced_filters, s);
        } else if area.show_advanced_modal() {
            if let Some(search) = area.advanced_search {
                modal::render(area, search, s);
            }
        }
    });
    sink.render(crate::view! {
        <div ..&bar_attrs>
            @if !basic_filters.is_empty() {
                <div class="kxed-bar-filter-fields">{&fields_view}</div>
            }
            <div class="kxed-bar-filter-actions">{&actions_view}</div>
        </div>
    });
}

fn write_drawer_trigger(area: &FilterArea<'_>, adv_active: usize, sink: &mut RenderSink<'_>) {
    let open = drawer_open(area);
    let mut attrs = AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Variant::Default.class())
        .class("kxed-bar-filter-advanced-trigger")
        .attr("type", "button")
        .aria("haspopup", "dialog")
        .aria("controls", area.id("bar-filter-drawer"))
        .aria("expanded", if open { "true" } else { "false" })
        .attr("x-ref", TRIGGER_REF)
        .attr("x-on:click", "kxedSet(true)")
        .attr("x-bind:aria-expanded", "kxedOpen() ? 'true' : 'false'");
    if adv_active > 0 {
        attrs = attrs.data("kxed-active", "true");
    }
    let label = area.text(&area.texts.advanced);
    let icon = icons::filter();
    sink.render(crate::view! {
        <button ..&attrs>
            {&icon}
            <span>{&label}</span>
            @if adv_active > 0 {
                <span class="kxed-query-filter-count">{adv_active}</span>
            }
        </button>
    });
}

fn write_drawer(
    area: &FilterArea<'_>,
    advanced_filters: &[&dyn TableFilter],
    sink: &mut RenderSink<'_>,
) {
    let open = drawer_open(area);
    let backdrop_attrs = drawer_shown(AttrBag::new(), open)
        .class("kxed-bar-filter-backdrop")
        .attr("x-on:click", "kxedSet(false)");
    let drawer_id = area.id("bar-filter-drawer");
    let title = area.text(&area.texts.advanced);
    let drawer_attrs = drawer_shown(
        AttrBag::new()
            .id(&drawer_id)
            .class("kxed-bar-filter-drawer")
            .tabindex(-1)
            .role("dialog")
            .aria("modal", "true")
            .aria("label", &title),
        open,
    )
    .attr("x-ref", PANEL_REF)
    .attr("x-on:keydown.escape.window", "kxedEscape($event)")
    .attr("x-on:keydown.tab.window", "kxedTrap($event)")
    .data("kxed-filter-form", "")
    .data(
        "livecell-key",
        format!("bar-filter-drawer:{}", area.state.table()),
    );
    let close = crate::sdui::close_button(
        area.text(&area.texts.close),
        crate::sdui::Size::Md,
        crate::sdui::CloseVariant::Subtle,
        AttrBag::new().attr("x-on:click", "kxedSet(false)"),
    );
    let body_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        for filter in advanced_filters {
            let prepared = area.prepared(*filter).drafting();
            let label = filter.label(&area.ctx);
            write_field(&label, false, |inner| filter.control(&prepared, inner), s);
        }
    });
    let footer_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        write_action_button(area, &area.text(&area.texts.reset), FILTER_RESET, false, s);
        write_submit_button(area, &area.text(&area.texts.submit), s);
    });
    sink.render(crate::view! {
        <div ..&backdrop_attrs></div>
        <div ..&drawer_attrs>
            <div class="kxed-bar-filter-drawer-head">
                <span class="kxed-bar-filter-drawer-title">{&title}</span>
                {&close}
            </div>
            <div class="kxed-bar-filter-drawer-body">{&body_view}</div>
            <div class="kxed-bar-filter-drawer-footer">{&footer_view}</div>
        </div>
    });
}
