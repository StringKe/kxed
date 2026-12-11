//! 筛选区。折叠面板排布下是工具条里的面板加一条「已生效筛选」指示带；查询表单排在工具条上方，浮层筛选标签放进工具条。
//! 清除走 `data-livecell-navigate` 链接而不是按钮：筛选是可分享、可回退、可粘贴的 URL 状态，清掉一维应当同样能被浏览器回退带回来。

use super::super::Frame;
use crate::sdui::schema::ElementKind;
use crate::sdui::table::filter::{
    query_scope, render_light, render_query, render_query_trigger, FilterArea, FiltersLayout,
    PreparedFilter,
};
use crate::sdui::{Html, HtmlA, HtmlDetails, HtmlDiv, HtmlSpan, HtmlSummary, ToHtml};

fn area<'a>(frame: &Frame<'a>) -> FilterArea<'a> {
    let table: &'a crate::sdui::table::Table = frame.table;
    let toolbar = &table.toolbar;
    FilterArea {
        state: frame.state,
        ctx: frame.ctx,
        filters: &toolbar.filters,
        texts: &toolbar.filter_texts,
        visible: toolbar.visible_filter_count,
        trigger: false,
    }
}

fn layout(frame: &Frame<'_>) -> FiltersLayout {
    frame.table.toolbar.filters_layout
}

/// 查询表单在窄屏的抽屉开合作用域，写在表格外壳上，工具条里的「筛选」按钮与表单同在其中。
pub(super) fn query_wrap(frame: &Frame<'_>, wrap: HtmlDiv) -> HtmlDiv {
    if layout(frame) == FiltersLayout::Query && !frame.table.toolbar.filters.is_empty() {
        return query_scope(&area(frame), wrap);
    }
    wrap
}

/// 工具条上方的查询表单。只在 `FiltersLayout::Query` 下出现。
pub(super) fn query_form(frame: &Frame<'_>) -> Option<Html> {
    (layout(frame) == FiltersLayout::Query)
        .then(|| render_query(&area(frame)))
        .flatten()
}

/// 工具条里的筛选入口：折叠面板、一行浮层筛选标签，或查询表单在窄屏的「筛选」按钮。
pub(super) fn panel(frame: &Frame<'_>) -> Option<Html> {
    match layout(frame) {
        FiltersLayout::Panel => details(frame),
        FiltersLayout::Light => render_light(&area(frame)),
        FiltersLayout::Query => {
            (!frame.table.toolbar.filters.is_empty()).then(|| render_query_trigger(&area(frame)))
        }
    }
}

fn details(frame: &Frame<'_>) -> Option<Html> {
    let filters = &frame.table.toolbar.filters;
    if filters.is_empty() {
        return None;
    }
    let mut active = 0usize;
    let mut body = HtmlDiv::new();
    for filter in filters {
        let prepared = PreparedFilter::new(frame.state, frame.ctx, filter.keys());
        if filter.summary(&prepared).is_some() {
            active += 1;
        }
        let label = filter.label(&frame.ctx);
        let control = filter.control(&prepared);
        if has_matching_inner_label(control.rendered(), &label) {
            body = body.child(control);
        } else {
            body = body.child(
                HtmlDiv::new()
                    .class(ElementKind::FIELD.default_classes())
                    .child(
                        HtmlSpan::new()
                            .class(ElementKind::LABEL.default_classes())
                            .child(Html::text(&label)),
                    )
                    .child(control),
            );
        }
    }
    let mut summary = HtmlSummary::new().child(Html::text(
        &frame.table.toolbar.filter_texts.label.get(&frame.ctx),
    ));
    if active > 0 {
        summary = summary.child(
            HtmlSpan::new()
                .class("kxed-table-filter-count")
                .child(Html::text(&active.to_string())),
        );
    }
    Some(
        HtmlDetails::new()
            .class(ElementKind::TABLE_FILTER_PANEL.default_classes())
            .child(summary)
            .child(body)
            .to_html(),
    )
}

/// 查询表单与浮层筛选自己显示当前值与清除入口，指示带只属于折叠面板排布。
pub(super) fn indicators(frame: &Frame<'_>) -> Option<Html> {
    if layout(frame) != FiltersLayout::Panel {
        return None;
    }
    let mut tags = Vec::new();
    for filter in &frame.table.toolbar.filters {
        let prepared = PreparedFilter::new(frame.state, frame.ctx, filter.keys());
        if let Some(text) = filter.indicator(&prepared) {
            tags.push(tag(&text, &prepared.clear_url()));
        }
    }
    if tags.is_empty() {
        return None;
    }
    let clear_all = HtmlA::new()
        .class(ElementKind::LINK.default_classes())
        .href(frame.state.clear_all_filters_url())
        .data("livecell-navigate", "")
        .child(Html::text(
            &frame.table.toolbar.filter_texts.clear_all.get(&frame.ctx),
        ));
    Some(
        HtmlDiv::new()
            .class(ElementKind::TABLE_FILTER_INDICATOR.default_classes())
            .children(tags)
            .child(clear_all)
            .to_html(),
    )
}

fn tag(text: &str, clear_url: &str) -> Html {
    HtmlA::new()
        .class(ElementKind::TAG.default_classes())
        .href(clear_url)
        .data("livecell-navigate", "")
        .child(Html::text(text))
        .to_html()
}

fn has_matching_inner_label(control_html: &str, label: &str) -> bool {
    let trimmed = label.trim();
    if trimmed.is_empty() || !control_html.contains("<label") {
        return false;
    }
    let escaped = Html::text(trimmed);
    let needle = format!(">{}</label>", escaped.rendered());
    control_html.contains(&needle)
}
