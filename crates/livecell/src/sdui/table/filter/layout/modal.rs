//! 次级高级筛选规则弹窗：常规页默认隐藏，显式配置或 URL 已有高级条件时在操作列渲染入口，点击居中弹出规则构造器。

use super::{builder, write_action_button, FilterArea};
use crate::sdui::icons;
use crate::sdui::overlay::drawer_field;
use crate::sdui::schema::{Color, ElementKind, Variant};
use crate::sdui::table::filter::bar::FilterBuilder;
use crate::sdui::table::state::{FILTER_RESET, FILTER_SUBMIT};
use crate::sdui::value::boolean_state;
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink};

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

pub(super) fn render(
    area: &FilterArea<'_>,
    filter_builder: &FilterBuilder,
    sink: &mut RenderSink<'_>,
) {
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

    let active_count = area.state.query().conditions().len();
    let modal_id = area.id("advanced-filter-modal");
    let label = area.text(&area.texts.advanced);
    let mut trigger_attrs = AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Default.class())
        .class(Variant::Ghost.class().unwrap_or_default())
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

    let backdrop_attrs = modal_shown(AttrBag::new(), open)
        .class("kxed-filter-modal-backdrop")
        .attr("x-on:click", "kxedSet(false)");
    let panel_attrs = modal_shown(
        AttrBag::new()
            .id(&modal_id)
            .class("kxed-filter-modal")
            .tabindex(-1)
            .role("dialog")
            .aria("modal", "true")
            .aria("label", &label),
        open,
    )
    .attr("x-ref", PANEL_REF)
    .attr("x-on:keydown.escape", "kxedEscape($event)")
    .data("kxed-filter-form", "")
    .data(
        "livecell-key",
        format!("advanced-filter-modal:{}", area.state.table()),
    );

    let close_attrs = AttrBag::new()
        .class("kxed-close-button")
        .class(Color::Default.class())
        .attr("type", "button")
        .aria("label", area.text(&area.texts.close))
        .attr("x-on:click", "kxedSet(false)");
    let close_icon = crate::sdui::close_icon();
    let trigger_icon = icons::sliders();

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
        builder::render(area, filter_builder, false, s);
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
                <div class="kxed-filter-modal-head">
                    <span class="kxed-filter-modal-title">{&label}</span>
                    <button ..&close_attrs>{&close_icon}</button>
                </div>
                <div class="kxed-filter-modal-body">{&body_view}</div>
                <div class="kxed-filter-modal-footer">
                    {&reset_view}
                    <button ..&submit_attrs>{&submit_label}</button>
                </div>
            </div>
        </div>
    });
}
