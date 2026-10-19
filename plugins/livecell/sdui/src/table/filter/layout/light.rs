//! 一行浮层筛选标签，对标 Ant ProComponents 的 LightFilter。标签显示字段名与已生效值的摘要，
//! 浮层里的控件绑到草稿，「应用」提交；单项清除与全部清除是可分享、可回退的导航链接。
//! 浮层开合与焦点是 Alpine 局部状态，与 Popover 一致，服务端只预先渲染内容。

use super::{field, filter_layout_style, submit_button, FilterArea};
use crate::overlay::DROPDOWN_TRANSITION;
use crate::schema::ElementKind;
use crate::table::filter::TableFilter;
use crate::{Html, HtmlA, HtmlButton, HtmlDiv, HtmlSpan, ToHtml};

const PANEL_REF: &str = "kxedLightPanel";
const TRIGGER_REF: &str = "kxedLightTrigger";

pub(crate) fn render(area: &FilterArea<'_>) -> Option<Html> {
    if area.filters.is_empty() {
        return None;
    }
    let mut bar = HtmlDiv::new()
        .class(ElementKind::LIGHT_FILTER.default_classes())
        .role("group")
        .aria("label", area.text(&area.texts.label))
        .data(
            "livecell-key",
            format!("light-filter:{}", area.state.table()),
        );
    let mut active = false;
    for (index, filter) in area.filters.iter().enumerate() {
        let (entry, summarized) = item(area, index, &**filter);
        active |= summarized;
        bar = bar.child(entry);
    }
    if active {
        bar = bar.child(
            HtmlA::new()
                .class(ElementKind::LINK.default_classes())
                .href(area.state.clear_all_filters_url())
                .data("livecell-navigate", "")
                .child(Html::text(&area.text(&area.texts.clear_all))),
        );
    }
    Some(bar.to_html().style(filter_layout_style()))
}

/// 一个筛选标签与它的浮层。返回值的第二项表示这一维当前是否生效。
fn item(area: &FilterArea<'_>, index: usize, filter: &dyn TableFilter) -> (Html, bool) {
    let applied = area.prepared(filter);
    let label = filter.label(&area.ctx);
    let summary = filter.summary(&applied);
    let panel_id = format!("{}-{index}", area.id("light-filter"));
    let mut trigger = HtmlButton::new()
        .class(ElementKind::LIGHT_FILTER_TRIGGER.default_classes())
        .r#type("button")
        .aria("haspopup", "dialog")
        .aria("controls", &panel_id)
        .aria("expanded", "false")
        .attr("x-ref", TRIGGER_REF)
        .attr("x-bind:aria-expanded", "open ? 'true' : 'false'")
        .attr("x-on:click", "toggle('first')")
        .child(
            HtmlSpan::new()
                .class("kxed-light-filter-label")
                .child(Html::text(&label)),
        );
    if let Some(summary) = &summary {
        trigger = trigger.data("kxed-active", "true").child(
            HtmlSpan::new()
                .class("kxed-light-filter-value")
                .child(Html::text(summary)),
        );
    }
    let clear = area.text(&area.texts.clear);
    let mut wrap = HtmlDiv::new()
        .class(ElementKind::LIGHT_FILTER_ITEM.default_classes())
        .attr(
            "x-data",
            format!("kxedDisclosure({{trigger: '{TRIGGER_REF}', panel: '{PANEL_REF}'}})"),
        )
        .attr("x-on:click.outside", "close()")
        .attr("x-on:focusout", "focusOut($event)")
        .attr("x-on:keydown.escape", "escape($event)")
        .child(trigger);
    if summary.is_some() {
        wrap = wrap.child(
            HtmlA::new()
                .class("kxed-light-filter-clear")
                .href(applied.clear_url())
                .data("livecell-navigate", "")
                .aria("label", format!("{clear} {label}"))
                .child(crate::close_icon()),
        );
    }
    let drafted = area.prepared(filter).drafting();
    let mut panel = HtmlDiv::new()
        .id(&panel_id)
        .class(ElementKind::LIGHT_FILTER_PANEL.default_classes())
        .role("dialog")
        .aria("label", &label)
        .tabindex(-1)
        .attr("x-ref", PANEL_REF)
        .attr("x-show", "open")
        .attr("x-cloak", "");
    for (name, value) in DROPDOWN_TRANSITION {
        panel = panel.attr(name, value);
    }
    let panel = panel
        .child(field(&label, filter.control(&drafted)))
        .child(footer(area, &applied.clear_url(), &clear));
    (wrap.child(panel).to_html(), summary.is_some())
}

fn footer(area: &FilterArea<'_>, clear_url: &str, clear: &str) -> Html {
    HtmlDiv::new()
        .class("kxed-light-filter-footer")
        .child(
            HtmlA::new()
                .class(ElementKind::LINK.default_classes())
                .href(clear_url)
                .data("livecell-navigate", "")
                .child(Html::text(clear)),
        )
        .child(submit_button(area, &area.text(&area.texts.apply)))
        .to_html()
}
