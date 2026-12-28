//! 业务高级搜索容器：按 `AdvancedSearchPresentation` 渲染为居中宽弹窗、右侧抽屉或内联独立卡片，底部固定「重置」「搜索」。

use super::bar::{BACKDROP_REF, DRAWER_TRANSITION};
use super::{
    FilterArea, NARROW_ONLY, WIDE_ONLY, filter_advanced_style, write_action_button,
    write_draft_fields, write_sheet_basic, write_sized_label, write_sized_title,
    write_submit_button,
};
use crate::sdui::icons;
use crate::sdui::overlay::{drawer_field, mark_open, write_state_input};
use crate::sdui::schema::{Color, ElementKind, Variant};
use crate::sdui::table::filter::TableFilter;
use crate::sdui::table::filter::{AdvancedSearch, AdvancedSearchPresentation};
use crate::sdui::table::state::{FILTER_RESET, FILTER_SUBMIT};
use crate::sdui::value::boolean_state;
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, push_style};

const PANEL_REF: &str = "kxedDrawerPanel";
const TRIGGER_REF: &str = "kxedDrawerTrigger";

const MODAL_TRANSITION: [(&str, &str); 4] = [
    ("x-transition:enter", "kxed-filter-modal-enter"),
    ("x-transition:enter-start", "kxed-filter-modal-enter-start"),
    ("x-transition:leave", "kxed-filter-modal-leave"),
    ("x-transition:leave-end", "kxed-filter-modal-leave-end"),
];

fn modal_path(area: &FilterArea<'_>) -> String {
    drawer_field(&format!("{}-advanced-filters", area.state.table()))
}

fn modal_open(area: &FilterArea<'_>) -> bool {
    boolean_state(area.ctx.get(&modal_path(area))).unwrap_or(false)
}

fn modal_shown(attrs: AttrBag, open: bool, transition: [(&str, &str); 4]) -> AttrBag {
    let attrs = attrs.attr("x-show", "kxedOpen()");
    let attrs = if open {
        attrs
    } else {
        attrs.attr("x-cloak", "")
    };
    transition
        .into_iter()
        .fold(attrs, |attrs, (name, value)| attrs.attr(name, value))
}

pub(crate) fn render(area: &FilterArea<'_>, search: &AdvancedSearch, sink: &mut RenderSink<'_>) {
    render_with(area, search, &[], &[], sink);
}

/// `leading` 是 Bar 排布里 `.advanced(..)` 的筛选，排在业务表单前面，与它共用一个入口和一个面板。
/// `basic` 是 Bar 的基础筛选，只在窄屏进面板；非空时入口与标题在窄屏改叫「筛选」。
pub(crate) fn render_with(
    area: &FilterArea<'_>,
    search: &AdvancedSearch,
    basic: &[&dyn TableFilter],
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
    // 开合只暂存在浏览器，随「搜索」「重置」这类真实请求送达；只开合不回传服务端。
    let options = serde_json::json!({"path": path, "open": open});
    let scope_attrs = AttrBag::new()
        .class("kxed-filter-modal-scope")
        .attr("x-data", format!("kxedDrawer({options})"))
        .attr("x-effect", "kxedSync()");
    let state_view = Lazy::new(|s: &mut RenderSink<'_>| write_state_input(&path, open, false, s));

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
    // 抽屉面板带 bar 抽屉的类名，过渡类名要跟着用它那一套才有滑入规则。
    let transition = if is_drawer {
        DRAWER_TRANSITION
    } else {
        MODAL_TRANSITION
    };
    let backdrop_attrs = modal_shown(AttrBag::new(), open, transition)
        .class(backdrop_class)
        .attr("x-on:click", "kxedSet(false)")
        .attr("x-ref", BACKDROP_REF);
    let title_id = format!("{modal_id}-title");
    let mut panel_attrs = AttrBag::new()
        .id(&modal_id)
        .class(panel_class)
        .tabindex(-1)
        .role("dialog")
        .aria("modal", "true");
    panel_attrs = if basic.is_empty() {
        panel_attrs.aria("label", &label)
    } else {
        panel_attrs.aria("labelledby", &title_id)
    };
    let panel_attrs = mark_open(modal_shown(panel_attrs, open, transition), open)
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
        write_sheet_basic(area, basic, s);
        write_draft_fields(area, leading, s);
        search.render(area, s);
    });
    let reset_view = Lazy::new(|s: &mut RenderSink<'_>| {
        write_action_button(area, &reset_label, FILTER_RESET, false, s);
    });
    let trigger_labels = Lazy::new(|s: &mut RenderSink<'_>| {
        if basic.is_empty() {
            let label = label.as_str();
            s.render(crate::view! {
                <span>{label}</span>
                @if active_count > 0 {
                    <span class="kxed-query-filter-count">{active_count}</span>
                }
            });
        } else {
            let filters = area.text(&area.texts.label);
            write_sized_label(WIDE_ONLY, &label, active_count, s);
            write_sized_label(NARROW_ONLY, &filters, area.active_count(), s);
        }
    });
    let title_view = Lazy::new(|s: &mut RenderSink<'_>| {
        if basic.is_empty() {
            let label = label.as_str();
            s.render(crate::view! {
                <span class={title_class}>{label}</span>
            });
        } else {
            let filters = area.text(&area.texts.label);
            write_sized_title(title_class, &title_id, &label, &filters, s);
        }
    });

    sink.render(crate::view! {
        <div ..&scope_attrs>
            {&state_view}
            <button ..&trigger_attrs>
                {&trigger_icon}
                {&trigger_labels}
            </button>
            <div ..&backdrop_attrs></div>
            <div ..&panel_attrs>
                <div class={head_class}>
                    {&title_view}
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

#[cfg(test)]
mod tests {
    use crate::sdui::SchemaComponentExt;
    use crate::sdui::schema::ClosureCtx;
    use crate::sdui::table::{
        AdvancedSearch, MemoryRecords, Table, TableState, TextColumn, TextFilter,
    };
    use serde_json::json;
    use std::sync::Arc;

    #[tokio::test]
    async fn advanced_search_aligns_modal_and_drawer_transition_classes() {
        let mut state = TableState::new("items", Arc::new(MemoryRecords::new([json!({"id": 1})])));
        state.read_location("/items", None);
        state.load().await;

        let modal_html = Table::make(&state)
            .column(TextColumn::make("id"))
            .advanced_search(
                AdvancedSearch::new()
                    .modal()
                    .section("Basic", |s| s.filter(TextFilter::make("name"))),
            )
            .render_schema_to_string(&ClosureCtx::empty());
        assert!(
            modal_html.contains("x-transition:enter-start=\"kxed-filter-modal-enter-start\"")
                && modal_html.contains("x-transition:leave-end=\"kxed-filter-modal-leave-end\"")
                && !modal_html.contains("kxed-filter-modal-hidden"),
            "{modal_html}"
        );

        let drawer_html = Table::make(&state)
            .column(TextColumn::make("id"))
            .advanced_search(
                AdvancedSearch::new()
                    .drawer()
                    .section("Basic", |s| s.filter(TextFilter::make("name"))),
            )
            .render_schema_to_string(&ClosureCtx::empty());
        assert!(
            drawer_html.contains("x-transition:enter=\"kxed-bar-drawer-enter\"")
                && drawer_html.contains("x-transition:enter-start=\"kxed-bar-drawer-enter-start\"")
                && drawer_html.contains("x-transition:leave=\"kxed-bar-drawer-leave\"")
                && drawer_html.contains("x-transition:leave-end=\"kxed-bar-drawer-leave-end\"")
                && !drawer_html.contains("kxed-filter-modal-enter"),
            "{drawer_html}"
        );
    }
}
