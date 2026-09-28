//! 栅格查询表单，对标 Ant ProComponents 的 QueryFilter。控件绑到草稿，「查询」把草稿并进查询，
//! 「重置」恢复默认筛选。超过可见数的筛选项带 `hidden` 留在 DOM 里，展开状态是服务端 state，
//! 折叠时仍在生效的筛选因此不会随控件一起从页面上消失。

use super::{action_button, field, filter_layout_style, submit_button, FilterArea};
use crate::schema::{Color, ElementKind, Variant};
use crate::table::state::FILTER_RESET;
use crate::{Html, HtmlButton, HtmlDiv, ToHtml};
use serde_json::json;

pub(crate) fn render(area: &FilterArea<'_>) -> Option<Html> {
    if area.filters.is_empty() {
        return None;
    }
    let open = area.state.filters_open();
    let collapsible = area.filters.len() > area.visible;
    let id = area.id("query-filter");
    let mut form = HtmlDiv::new()
        .id(&id)
        .class(ElementKind::QUERY_FILTER.default_classes())
        .role("search")
        .aria("label", area.text(&area.texts.label))
        .data(
            "livecell-key",
            format!("query-filter:{}", area.state.table()),
        );
    for (index, filter) in area.filters.iter().enumerate() {
        let prepared = area.prepared(&**filter).drafting();
        let folded = collapsible && !open && index >= area.visible;
        form = form.child(
            field(&filter.label(&area.ctx), filter.control(&prepared))
                .hidden(folded)
                .to_html(),
        );
    }
    let mut actions = HtmlDiv::new()
        .class(ElementKind::QUERY_FILTER_ACTIONS.default_classes())
        .child(action_button(
            area,
            &area.text(&area.texts.reset),
            FILTER_RESET,
            false,
        ))
        .child(submit_button(area, &area.text(&area.texts.submit)));
    if collapsible {
        actions = actions.child(toggle(area, &id, open));
    }
    Some(form.child(actions).to_html().style(filter_layout_style()))
}

/// 展开按钮写绝对的布尔值而不是切换意图，重挂回放与连点都落在同一个结论上。
fn toggle(area: &FilterArea<'_>, controls: &str, open: bool) -> Html {
    let label = if open {
        area.text(&area.texts.collapse)
    } else {
        area.text(&area.texts.expand)
    };
    let params = json!([area.state.filters_open_target(), !open]);
    HtmlButton::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Primary.class())
        .class(Variant::Ghost.class().unwrap_or_default())
        .r#type("button")
        .aria("expanded", if open { "true" } else { "false" })
        .aria("controls", controls)
        .attr("x-data", "{}")
        .attr(
            "x-on:click",
            format!("window.$kxed.request.update(...{params})"),
        )
        .child(Html::text(&label))
        .to_html()
}
