//! 业务高级搜索容器：按 `AdvancedSearchPresentation` 渲染为居中宽弹窗、右侧抽屉或内联独立卡片，底部固定「重置」「搜索」。

use super::{
    filter_advanced_style, write_action_button, write_field, write_submit_button, FilterArea,
};
use crate::sdui::icons;
use crate::sdui::overlay::drawer_field;
use crate::sdui::schema::{Color, ElementKind, Variant};
use crate::sdui::table::filter::TableFilter;
use crate::sdui::table::filter::{AdvancedSearch, AdvancedSearchPresentation};
use crate::sdui::table::state::{FILTER_RESET, FILTER_SUBMIT};
use crate::sdui::value::boolean_state;
use crate::sdui::{push_style, AttrBag, AttrBagExt, Lazy, RenderSink};

const PANEL_REF: &str = "kxedDrawerPanel";
const TRIGGER_REF: &str = "kxedDrawerTrigger";
const STATE_REF: &str = "kxedDrawerState";

const MODAL_TRANSITION: [(&str, &str); 4] = [
    ("x-transition:enter", "kxed-filter-modal-enter"),
    ("x-transition:enter-start", "kxed-filter-modal-hidden"),
    ("x-transition:leave", "kxed-filter-modal-leave"),
    ("x-transition:leave-end", "kxed-filter-modal-hidden"),
];

fn modal_path(area: &FilterArea<'_>) -> String {
    drawer_field(&format!("{}-advanced-filters", area.state.table()))
}

fn modal_open(area: &FilterArea<'_>) -> bool {
    boolean_state(area.ctx.get(&modal_path(area))).unwrap_or(false)
}

fn modal_shown(attrs: AttrBag, open: bool) -> AttrBag {
    let attrs = attrs.attr("x-show", "kxedOpen()");
    let attrs = if open {
        attrs
    } else {
        attrs.attr("x-cloak", "")
    };
    MODAL_TRANSITION
        .into_iter()
        .fold(attrs, |attrs, (name, value)| attrs.attr(name, value))
}

pub(crate) fn render(area: &FilterArea<'_>, search: &AdvancedSearch, sink: &mut RenderSink<'_>) {
    render_with(area, search, &[], sink);
}

/// `leading` 是 Bar 排布里 `.advanced(..)` 的筛选，排在业务表单前面，与它共用一个入口和一个面板。
pub(crate) fn render_with(
    area: &FilterArea<'_>,
    search: &AdvancedSearch,
    leading: &[&dyn TableFilter],
    sink: &mut RenderSink<'_>,
) {
    crate::sdui::bundles::push_sdui_components(sink);
    push_style(sink, filter_advanced_style());
    if search.current_presentation() == AdvancedSearchPresentation::Inline {
        render_inline_card(area, search, sink);
        return;
    }
    let is_drawer = search.current_presentation() == AdvancedSearchPresentation::Drawer;
    let path = modal_path(area);
    let open = modal_open(area);
    let options = serde_json::json!({"path": path, "open": open, "live": true});
    let scope_attrs = AttrBag::new()
        .class("kxed-filter-modal-scope")
        .attr("x-data", format!("kxedDrawer({options})"))
        .attr("x-effect", "kxedSync()");

    let state_attrs = AttrBag::new()
        .attr("type", "hidden")
        .attr("value", if open { "true" } else { "false" })
        .attr("x-ref", STATE_REF)
        .data("livecell-model", format!("field:{path}"))
        .data("livecell-debounce", "0");

    let active_count = area.advanced_active_count()
        + leading
            .iter()
            .filter(|filter| filter.summary(&area.prepared(**filter)).is_some())
            .count();
    let modal_id = area.id("advanced-filter-modal");
    let label = search.resolved_title(&area.ctx, &area.texts.advanced);
    let mut trigger_attrs = AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Variant::Default.class())
        .class("kxed-query-filter-advanced-trigger")
        .attr("type", "button")
        .aria("haspopup", "dialog")
        .aria("controls", &modal_id)
        .aria("expanded", if open { "true" } else { "false" })
        .attr("x-ref", TRIGGER_REF)
        .attr("x-on:click", "kxedSet(true)")
        .attr("x-bind:aria-expanded", "kxedOpen() ? 'true' : 'false'");
    if active_count > 0 {
        trigger_attrs = trigger_attrs.data("kxed-active", "true");
    }

    let backdrop_class = if is_drawer {
        "kxed-bar-filter-backdrop"
    } else {
        "kxed-filter-modal-backdrop"
    };
    let panel_class = if is_drawer {
        "kxed-bar-filter-drawer"
    } else {
        "kxed-filter-modal"
    };
    let head_class = if is_drawer {
        "kxed-bar-filter-drawer-head"
    } else {
        "kxed-filter-modal-head"
    };
    let title_class = if is_drawer {
        "kxed-bar-filter-drawer-title"
    } else {
        "kxed-filter-modal-title"
    };
    let body_class = if is_drawer {
        "kxed-bar-filter-drawer-body"
    } else {
        "kxed-filter-modal-body"
    };
    let footer_class = if is_drawer {
        "kxed-bar-filter-drawer-footer"
    } else {
        "kxed-filter-modal-footer"
    };
    let backdrop_attrs = modal_shown(AttrBag::new(), open)
        .class(backdrop_class)
        .attr("x-on:click", "kxedSet(false)");
    let panel_attrs = modal_shown(
        AttrBag::new()
            .id(&modal_id)
            .class(panel_class)
            .tabindex(-1)
            .role("dialog")
            .aria("modal", "true")
            .aria("label", &label),
        open,
    )
    .attr("x-ref", PANEL_REF)
    .attr("x-on:keydown.escape.window", "kxedEscape($event)")
    .attr("x-on:keydown.tab.window", "kxedTrap($event)")
    .data("kxed-filter-form", "")
    .data(
        "livecell-key",
        format!("advanced-filter-modal:{}", area.state.table()),
    );

    let close = crate::sdui::close_button(
        area.text(&area.texts.close),
        crate::sdui::Size::Md,
        crate::sdui::CloseVariant::Subtle,
        AttrBag::new().attr("x-on:click", "kxedSet(false)"),
    );
    let trigger_icon = icons::filter();

    let submit_label = area.text(&area.texts.submit);
    let submit_attrs = AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Primary.class())
        .attr("type", "button")
        .data("livecell-click", area.state.filters_action())
        .data(
            "livecell-params",
            serde_json::json!([FILTER_SUBMIT]).to_string(),
        )
        .data("kxed-filter-submit", "")
        .attr("x-on:click", "kxedSet(false)");

    let reset_label = area.text(&area.texts.reset);
    let body_view = Lazy::new(|s: &mut RenderSink<'_>| {
        for filter in leading {
            let prepared = area.prepared(*filter).drafting();
            let label = filter.label(&area.ctx);
            write_field(&label, false, |inner| filter.control(&prepared, inner), s);
        }
        search.render(area, s);
    });
    let reset_view = Lazy::new(|s: &mut RenderSink<'_>| {
        write_action_button(area, &reset_label, FILTER_RESET, false, s);
    });

    sink.render(crate::view! {
        <div ..&scope_attrs>
            <input ..&state_attrs>
            <button ..&trigger_attrs>
                {&trigger_icon}
                <span>{&label}</span>
                @if active_count > 0 {
                    <span class="kxed-query-filter-count">{active_count}</span>
                }
            </button>
            <div ..&backdrop_attrs></div>
            <div ..&panel_attrs>
                <div class={head_class}>
                    <span class={title_class}>{&label}</span>
                    {&close}
                </div>
                <div class={body_class}>{&body_view}</div>
                <div class={footer_class}>
                    {&reset_view}
                    <button ..&submit_attrs>{&submit_label}</button>
                </div>
            </div>
        </div>
    });
}

fn render_inline_card(area: &FilterArea<'_>, search: &AdvancedSearch, sink: &mut RenderSink<'_>) {
    let label = search.resolved_title(&area.ctx, &area.texts.advanced);
    let card_attrs = AttrBag::new()
        .id(area.id("advanced-search-card"))
        .class("kxed-advanced-search-card")
        .role("search")
        .aria("label", &label)
        .data("kxed-filter-form", "")
        .data(
            "livecell-key",
            format!("advanced-search-card:{}", area.state.table()),
        );
    let body_view = Lazy::new(|s: &mut RenderSink<'_>| {
        search.render(area, s);
    });
    let footer_view = Lazy::new(|s: &mut RenderSink<'_>| {
        write_action_button(area, &area.text(&area.texts.reset), FILTER_RESET, false, s);
        write_submit_button(area, &area.text(&area.texts.submit), s);
    });
    sink.render(crate::view! {
        <div ..&card_attrs>
            <div class="kxed-advanced-search-card-head">
                <h2 class="kxed-advanced-search-card-title">{&label}</h2>
            </div>
            {&body_view}
            <div class="kxed-advanced-search-card-footer">{&footer_view}</div>
        </div>
    });
}
