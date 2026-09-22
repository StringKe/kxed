//! 筛选面板与「已生效筛选」指示条。清除走 `data-livecell-navigate` 链接而不是按钮：
//! 筛选是可分享、可回退、可粘贴的 URL 状态，清掉一维应当同样能被浏览器回退带回来。

use super::super::Frame;
use crate::schema::ElementKind;
use crate::table::filter::PreparedFilter;
use crate::{Html, HtmlA, HtmlDetails, HtmlDiv, HtmlSpan, HtmlSummary, ToHtml};

pub(super) fn panel(frame: &Frame<'_>) -> Option<Html> {
    let filters = &frame.table.toolbar.filters;
    if filters.is_empty() {
        return None;
    }
    let mut body = HtmlDiv::new();
    for filter in filters {
        let prepared = PreparedFilter::new(frame.state, frame.ctx, filter.keys());
        body = body.child(
            HtmlDiv::new()
                .class(ElementKind::FIELD.default_classes())
                .child(
                    HtmlSpan::new()
                        .class(ElementKind::LABEL.default_classes())
                        .child(Html::text(&filter.label(&frame.ctx))),
                )
                .child(filter.control(&prepared)),
        );
    }
    Some(
        HtmlDetails::new()
            .class(ElementKind::TABLE_FILTER_PANEL.default_classes())
            .child(HtmlSummary::new().child(Html::text(
                &frame.table.toolbar.filters_label.get(&frame.ctx),
            )))
            .child(body)
            .to_html(),
    )
}

pub(super) fn indicators(frame: &Frame<'_>) -> Option<Html> {
    let mut chips = Vec::new();
    for filter in &frame.table.toolbar.filters {
        let prepared = PreparedFilter::new(frame.state, frame.ctx, filter.keys());
        if let Some(text) = filter.indicator(&prepared) {
            chips.push(chip(&text, &prepared.clear_url()));
        }
    }
    if chips.is_empty() {
        return None;
    }
    let clear_all = HtmlA::new()
        .class(ElementKind::LINK.default_classes())
        .href(frame.state.clear_all_filters_url())
        .data("livecell-navigate", "")
        .child(Html::text(
            &frame.table.toolbar.clear_filters_label.get(&frame.ctx),
        ));
    Some(
        HtmlDiv::new()
            .class(ElementKind::TABLE_FILTER_INDICATOR.default_classes())
            .children(chips)
            .child(clear_all)
            .to_html(),
    )
}

fn chip(text: &str, clear_url: &str) -> Html {
    HtmlA::new()
        .class(ElementKind::TAG.default_classes())
        .href(clear_url)
        .data("livecell-navigate", "")
        .child(Html::text(text))
        .to_html()
}
