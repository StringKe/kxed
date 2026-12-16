//! 顶部查询卡片窄屏底部抽屉的开合作用域、标题栏、触发入口与遮罩。

use super::{filter_layout_style, FilterArea};
use crate::sdui::overlay::drawer_field;
use crate::sdui::schema::{ElementKind, Variant};
use crate::sdui::value::boolean_state;
use crate::sdui::{push_style, AttrBag, AttrBagExt, RenderSink};

pub(super) const PANEL_REF: &str = "kxedDrawerPanel";
const TRIGGER_REF: &str = "kxedDrawerTrigger";
const STATE_REF: &str = "kxedDrawerState";
const OPEN_ATTRIBUTE: &str = "kxedOpen() ? 'true' : 'false'";
/// 表单收成底部抽屉的视口宽度，与 filter-layout.css 里窄屏段的断点一致；只有这时 Escape 与 Tab 才按模态处理。
const SHEET_MEDIA: &str = "(max-width: 40rem)";

/// 窄屏抽屉与遮罩的进出场：起止态与过渡写在 filter-layout.css。
const TRANSITION: [(&str, &str); 4] = [
    ("x-transition:enter", "kxed-query-enter"),
    ("x-transition:enter-start", "kxed-query-hidden"),
    ("x-transition:leave", "kxed-query-leave"),
    ("x-transition:leave-end", "kxed-query-hidden"),
];

pub(super) fn shown(attrs: AttrBag, open: bool) -> AttrBag {
    let attrs = attrs.attr("x-show", "kxedOpen()");
    let attrs = if open {
        attrs
    } else {
        attrs.attr("x-cloak", "")
    };
    TRANSITION
        .into_iter()
        .fold(attrs, |attrs, (name, value)| attrs.attr(name, value))
}

fn sheet_path(area: &FilterArea<'_>) -> String {
    drawer_field(&format!("{}-filters", area.state.table()))
}

pub(super) fn sheet_open(area: &FilterArea<'_>) -> bool {
    boolean_state(area.ctx.get(&sheet_path(area))).unwrap_or(false)
}

/// 窄屏抽屉的开合作用域属性。
pub(crate) fn scope_attrs(area: &FilterArea<'_>, attrs: AttrBag) -> AttrBag {
    let path = sheet_path(area);
    let open = sheet_open(area);
    let options =
        serde_json::json!({"path": path, "open": open, "live": true, "media": SHEET_MEDIA});
    let action = serde_json::to_string(&area.state.filters_action()).expect("action serializes");
    attrs
        .attr("x-data", format!("kxedDrawer({options})"))
        .attr("x-effect", "kxedSync()")
        .attr(
            "x-on:kxed:message-completed.dot.window",
            format!("kxedCompleted($event, {action})"),
        )
}

/// 窄屏抽屉作用域内的隐藏状态 `<input>`，必须作为作用域元素的直接子元素写入。
pub(crate) fn write_scope_state(area: &FilterArea<'_>, sink: &mut RenderSink<'_>) {
    let path = sheet_path(area);
    let open = sheet_open(area);
    let attrs = AttrBag::new()
        .attr("type", "hidden")
        .attr("value", if open { "true" } else { "false" })
        .attr("x-ref", STATE_REF)
        .data("livecell-model", format!("field:{path}"))
        .data("livecell-debounce", "0");
    sink.render(crate::view! {
        <input ..&attrs>
    });
}

/// 窄屏工具条里的「筛选」入口，按钮上的数字是已经生效的筛选条数。宽屏下 CSS 把它收起。
pub(crate) fn trigger(area: &FilterArea<'_>, sink: &mut RenderSink<'_>) {
    push_style(sink, filter_layout_style());
    let active = area.active_count();
    let attrs = AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Variant::Default.class())
        .class("kxed-query-filter-trigger")
        .attr("type", "button")
        .aria("haspopup", "dialog")
        .aria("controls", area.id("query-filter"))
        .aria("expanded", if sheet_open(area) { "true" } else { "false" })
        .attr("x-ref", TRIGGER_REF)
        .attr("x-on:click", "kxedSet(true)")
        .attr("x-bind:aria-expanded", OPEN_ATTRIBUTE);
    let label = area.text(&area.texts.label);
    sink.render(crate::view! {
        <button ..&attrs>
            {&label}
            @if active > 0 {
                <span class="kxed-query-filter-count">{active}</span>
            }
        </button>
    });
}

/// 抽屉标题行与关闭按钮，宽屏下 CSS 把它收起。
pub(super) fn write_head(area: &FilterArea<'_>, sink: &mut RenderSink<'_>) {
    let close = crate::sdui::close_button(
        area.text(&area.texts.close),
        crate::sdui::Size::Md,
        crate::sdui::CloseVariant::Subtle,
        AttrBag::new().attr("x-on:click", "kxedSet(false)"),
    );
    let title = area.text(&area.texts.label);
    sink.render(crate::view! {
        <div class="kxed-query-filter-head">
            <span class="kxed-query-filter-title">{&title}</span>
            {&close}
        </div>
    });
}

/// 抽屉打开时盖住页面的遮罩，点它收起抽屉。
pub(super) fn write_backdrop(area: &FilterArea<'_>, sink: &mut RenderSink<'_>) {
    let attrs = shown(AttrBag::new(), sheet_open(area))
        .class("kxed-query-filter-backdrop")
        .attr("x-on:click", "kxedSet(false)");
    sink.render(crate::view! {
        <div ..&attrs></div>
    });
}
