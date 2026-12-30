//! 一行浮层筛选标签。标签显示字段名与已生效值的摘要，浮层里的控件绑到草稿，「应用」提交；单项清除与全部清除是可分享、可回退的导航链接。
//! 浮层开合与焦点是 Alpine 局部状态，与 Popover 一致，服务端只预先渲染内容。

use super::{
    FilterArea, filter_advanced_style, filter_light_style, modal, write_field, write_submit_button,
};
use crate::sdui::overlay::DROPDOWN_TRANSITION;
use crate::sdui::schema::ElementKind;
use crate::sdui::table::filter::TableFilter;
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, push_style};

const PANEL_REF: &str = "kxedLightPanel";
const TRIGGER_REF: &str = "kxedLightTrigger";

pub(crate) fn render(area: &FilterArea<'_>, sink: &mut RenderSink<'_>) -> bool {
    if area.filters.is_empty() && !area.show_advanced_modal() {
        return false;
    }
    crate::sdui::bundles::push_sdui_components(sink);
    push_style(sink, filter_light_style());
    if area.show_advanced_modal() {
        push_style(sink, filter_advanced_style());
    }
    let bar_id = area.id("light-filter-bar");
    let open = area.state.is_filters_open();
    let folding = area.has_explicit_advanced();
    let bar_attrs = AttrBag::new()
        .id(&bar_id)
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
            let folded = folding && !open && filter.is_advanced();
            active |= write_item(area, index, &**filter, folded, s);
        }
        if folding {
            write_toggle(area, &bar_id, open, s);
        }
        // 业务高级搜索弹窗入口排在浮层筛选标签之后。
        if area.show_advanced_modal()
            && let Some(search) = area.advanced_search
        {
            modal::render(area, search, s);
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

/// 一个筛选标签与它的浮层。返回值表示这一维是否与默认值不同。收起的高级筛选有取值时露出，已应用的条件不会藏进「展开」。
fn write_item(
    area: &FilterArea<'_>,
    index: usize,
    filter: &dyn TableFilter,
    folded: bool,
    sink: &mut RenderSink<'_>,
) -> bool {
    let applied = area.prepared(filter);
    let summary = filter.summary(&applied);
    if folded && summary.is_none() {
        return false;
    }
    let label = filter.label(&area.ctx);
    let idle = match &summary {
        Some(_) => None,
        None => filter.idle_summary(&area.ctx),
    };
    // 默认值照常显示，用弱化色，不带清除键。
    let active = summary.is_some() && applied.is_changed();
    let idle_attr = (!active).then_some("true");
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
    if active {
        trigger_attrs = trigger_attrs.data("kxed-active", "true");
    }

    let clear_link = active.then(|| {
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
                @if let Some(value) = summary_ref.or(idle.as_deref()) {
                    <span class="kxed-light-filter-value" data-kxed-idle={idle_attr}>{value}</span>
                }
                <span class="kxed-light-filter-chevron" aria-hidden="true">{crate::sdui::icons::chevron_down()}</span>
            </button>
            {clear_link_ref}
            <div ..&panel_attrs>{&panel_body}</div>
        </div>
    });
    active
}

/// 「展开」与「收起」切换高级筛选，开合存在表格状态里，与查询卡的展开键同一个字段。
fn write_toggle(area: &FilterArea<'_>, controls: &str, open: bool, sink: &mut RenderSink<'_>) {
    let label = if open {
        area.text(&area.texts.collapse)
    } else {
        area.text(&area.texts.expand)
    };
    let chevron = if open {
        crate::sdui::icons::chevron_up()
    } else {
        crate::sdui::icons::chevron_down()
    };
    let attrs = AttrBag::new()
        .class(ElementKind::LIGHT_FILTER_TRIGGER.default_classes())
        .attr("type", "button")
        .aria("expanded", if open { "true" } else { "false" })
        .aria("controls", controls)
        .data("livecell-update", area.state.filters_open_target())
        .data("livecell-update-value", (!open).to_string());
    sink.render(crate::view! {
        <button ..&attrs>
            <span class="kxed-light-filter-label">{&label}</span>
            <span class="kxed-light-filter-chevron" aria-hidden="true">{chevron}</span>
        </button>
    });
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
