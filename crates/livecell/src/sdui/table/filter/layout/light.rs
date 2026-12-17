//! 一行浮层筛选标签。标签显示字段名与已生效值的摘要，浮层里的控件绑到草稿，「应用」提交；单项清除与全部清除是可分享、可回退的导航链接。
//! 浮层开合与焦点是 Alpine 局部状态，与 Popover 一致，服务端只预先渲染内容。

use super::{filter_light_style, write_field, write_submit_button, FilterArea};
use crate::sdui::overlay::DROPDOWN_TRANSITION;
use crate::sdui::schema::ElementKind;
use crate::sdui::table::filter::TableFilter;
use crate::sdui::{push_style, AttrBag, AttrBagExt, RenderSink};

const PANEL_REF: &str = "kxedLightPanel";
const TRIGGER_REF: &str = "kxedLightTrigger";

pub(crate) fn render(area: &FilterArea<'_>, sink: &mut RenderSink<'_>) -> bool {
    if area.filters.is_empty() {
        return false;
    }
    crate::sdui::bundles::push_sdui_components(sink);
    push_style(sink, filter_light_style());
    let bar_attrs = AttrBag::new()
        .class(ElementKind::LIGHT_FILTER.default_classes())
        .role("group")
        .aria("label", area.text(&area.texts.label))
        .data(
            "livecell-key",
            format!("light-filter:{}", area.state.table()),
        );
    let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        let mut active = false;
        for (index, filter) in area.filters.iter().enumerate() {
            active |= write_item(area, index, &**filter, s);
        }
        if active {
            let clear_attrs = AttrBag::new()
                .class(ElementKind::LINK.default_classes())
                .attr("href", area.state.clear_all_filters_url())
                .data("livecell-navigate", "");
            let clear_all = area.text(&area.texts.clear_all);
            s.render(crate::view! {
                <a ..&clear_attrs>{&clear_all}</a>
            });
        }
    });
    sink.render(crate::view! {
        <div ..&bar_attrs>{&body}</div>
    });
    true
}

/// 一个筛选标签与它的浮层。返回值表示这一维当前是否生效。
fn write_item(
    area: &FilterArea<'_>,
    index: usize,
    filter: &dyn TableFilter,
    sink: &mut RenderSink<'_>,
) -> bool {
    let applied = area.prepared(filter);
    let label = filter.label(&area.ctx);
    let summary = filter.summary(&applied);
    let panel_id = format!("{}-{index}", area.id("light-filter"));
    let clear = area.text(&area.texts.clear);

    let wrap_attrs = AttrBag::new()
        .class(ElementKind::LIGHT_FILTER_ITEM.default_classes())
        .attr(
            "x-data",
            format!("kxedDisclosure({{trigger: '{TRIGGER_REF}', panel: '{PANEL_REF}'}})"),
        )
        .attr("x-on:click.outside", "close()")
        .attr("x-on:focusout", "focusOut($event)")
        .attr("x-on:keydown.escape", "escape($event)");

    let mut trigger_attrs = AttrBag::new()
        .class(ElementKind::LIGHT_FILTER_TRIGGER.default_classes())
        .attr("type", "button")
        .aria("controls", &panel_id)
        .aria("expanded", "false")
        .aria("haspopup", "dialog")
        .attr("x-ref", TRIGGER_REF)
        .attr("x-bind:aria-expanded", "open ? 'true' : 'false'")
        .attr("x-on:click", "toggle('first')");
    if summary.is_some() {
        trigger_attrs = trigger_attrs.data("kxed-active", "true");
    }

    let clear_link = summary.as_ref().map(|_| {
        crate::sdui::close_link(
            format!("{clear} {label}"),
            crate::sdui::Size::Sm,
            crate::sdui::CloseVariant::Transparent,
            AttrBag::new()
                .class("kxed-light-filter-clear")
                .data("livecell-navigate", "")
                .attr("href", applied.clear_url()),
        )
    });

    let drafted = area.prepared(filter).drafting();
    let mut panel_attrs = AttrBag::new()
        .id(&panel_id)
        .class(ElementKind::LIGHT_FILTER_PANEL.default_classes())
        .role("dialog")
        .aria("label", &label)
        .tabindex(-1)
        .attr("x-ref", PANEL_REF)
        .attr("x-show", "open")
        .attr("x-cloak", "");
    for (name, value) in DROPDOWN_TRANSITION {
        panel_attrs = panel_attrs.attr(name, value);
    }

    let summary_ref = summary.as_deref();
    let clear_link_ref = clear_link.as_ref();
    let clear_url = applied.clear_url();
    let label_ref = label.as_str();
    let panel_body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        write_field(label_ref, false, |inner| filter.control(&drafted, inner), s);
        write_footer(area, &clear_url, &clear, s);
    });

    sink.render(crate::view! {
        <div ..&wrap_attrs>
            <button ..&trigger_attrs>
                <span class="kxed-light-filter-label">{label_ref}</span>
                @if let Some(summary) = summary_ref {
                    <span class="kxed-light-filter-value">{summary}</span>
                }
                <span class="kxed-light-filter-chevron" aria-hidden="true">{crate::sdui::icons::chevron_down()}</span>
            </button>
            {clear_link_ref}
            <div ..&panel_attrs>{&panel_body}</div>
        </div>
    });
    summary.is_some()
}

fn write_footer(area: &FilterArea<'_>, clear_url: &str, clear: &str, sink: &mut RenderSink<'_>) {
    let link_attrs = AttrBag::new()
        .class(ElementKind::LINK.default_classes())
        .attr("href", clear_url)
        .data("livecell-navigate", "");
    let apply_label = area.text(&area.texts.apply);
    let submit = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        write_submit_button(area, &apply_label, s);
    });
    sink.render(crate::view! {
        <div class="kxed-light-filter-footer">
            <a ..&link_attrs>{clear}</a>
            {&submit}
        </div>
    });
}
