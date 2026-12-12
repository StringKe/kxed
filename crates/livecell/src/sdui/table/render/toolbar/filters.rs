//! 筛选区。折叠面板排布下是工具条里的面板加一条「已生效筛选」指示带；查询表单排在工具条上方，浮层筛选标签放进工具条。
//! 清除走 `data-livecell-navigate` 链接而不是按钮：筛选是可分享、可回退、可粘贴的 URL 状态，清掉一维应当同样能被浏览器回退带回来。

use super::super::Frame;
use crate::sdui::schema::ElementKind;
use crate::sdui::table::filter::{
    query_scope_attrs, render_light, render_query, render_query_trigger, write_query_scope_state,
    FilterArea, FiltersLayout, PreparedFilter,
};
use crate::sdui::{escape_text_into, render_with_assets, AttrBag, AttrBagExt, RenderSink};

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

/// 查询表单在窄屏的抽屉开合作用域属性，写在表格外壳上，工具条里的「筛选」按钮与表单同在其中。
pub(super) fn query_wrap_attrs(frame: &Frame<'_>, wrap: AttrBag) -> AttrBag {
    if layout(frame) == FiltersLayout::Query && !frame.table.toolbar.filters.is_empty() {
        return query_scope_attrs(&area(frame), wrap);
    }
    wrap
}

/// 查询表单作用域的隐藏状态输入，写在表格外壳内部起始位置。
pub(super) fn write_query_wrap_state(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    if layout(frame) == FiltersLayout::Query && !frame.table.toolbar.filters.is_empty() {
        write_query_scope_state(&area(frame), sink);
    }
}

/// 工具条上方的查询表单。只在 `FiltersLayout::Query` 下出现。
pub(super) fn query_form(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    if layout(frame) == FiltersLayout::Query {
        render_query(&area(frame), sink);
    }
}

/// 工具条里的筛选入口：折叠面板、一行浮层筛选标签，或查询表单在窄屏的「筛选」按钮。
pub(super) fn panel(frame: &Frame<'_>, sink: &mut RenderSink<'_>) -> bool {
    match layout(frame) {
        FiltersLayout::Panel => details(frame, sink),
        FiltersLayout::Light => render_light(&area(frame), sink),
        FiltersLayout::Query => {
            if frame.table.toolbar.filters.is_empty() {
                return false;
            }
            render_query_trigger(&area(frame), sink);
            true
        }
    }
}

fn details(frame: &Frame<'_>, sink: &mut RenderSink<'_>) -> bool {
    let filters = &frame.table.toolbar.filters;
    if filters.is_empty() {
        return false;
    }
    let mut active = 0usize;
    let mut controls = Vec::with_capacity(filters.len());
    for filter in filters {
        let prepared = PreparedFilter::new(frame.state, frame.ctx, filter.keys());
        if filter.summary(&prepared).is_some() {
            active += 1;
        }
        let label = filter.label(&frame.ctx);
        let (control_html, control_assets) =
            render_with_assets(|s| filter.control(&prepared, s));
        controls.push((label, control_html, control_assets));
    }
    let details_attrs = AttrBag::new().class(ElementKind::TABLE_FILTER_PANEL.default_classes());
    sink.buf.push_static("<details");
    details_attrs.write_to(sink.buf);
    sink.buf.push_static("><summary>");
    sink.buf
        .push_escaped(&frame.table.toolbar.filter_texts.label.get(&frame.ctx));
    if active > 0 {
        sink.buf
            .push_static("<span class=\"kxed-table-filter-count\">");
        sink.buf.push_usize(active);
        sink.buf.push_static("</span>");
    }
    sink.buf.push_static("</summary><div>");
    for (label, control_html, control_assets) in controls {
        sink.assets.extend_assets(&control_assets);
        if has_matching_inner_label(&control_html, &label) {
            sink.buf.push_raw(&control_html);
        } else {
            sink.buf.push_static("<div class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::FIELD.default_classes());
            sink.buf.push_static("\"><span class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::LABEL.default_classes());
            sink.buf.push_static("\">");
            sink.buf.push_escaped(&label);
            sink.buf.push_static("</span>");
            sink.buf.push_raw(&control_html);
            sink.buf.push_static("</div>");
        }
    }
    sink.buf.push_static("</div></details>");
    true
}

/// 查询表单与浮层筛选自己显示当前值与清除入口，指示带只属于折叠面板排布。
pub(super) fn indicators(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    if layout(frame) != FiltersLayout::Panel {
        return;
    }
    let mut tags = Vec::new();
    for filter in &frame.table.toolbar.filters {
        let prepared = PreparedFilter::new(frame.state, frame.ctx, filter.keys());
        if let Some(text) = filter.indicator(&prepared) {
            tags.push((text, prepared.clear_url()));
        }
    }
    if tags.is_empty() {
        return;
    }
    sink.buf.push_static("<div class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::TABLE_FILTER_INDICATOR.default_classes());
    sink.buf.push_static("\">");
    for (text, clear_url) in tags {
        tag(&text, &clear_url, sink);
    }
    let clear_attrs = AttrBag::new()
        .class(ElementKind::LINK.default_classes())
        .attr("href", frame.state.clear_all_filters_url())
        .data("livecell-navigate", "");
    sink.buf.push_static("<a");
    clear_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    sink.buf
        .push_escaped(&frame.table.toolbar.filter_texts.clear_all.get(&frame.ctx));
    sink.buf.push_static("</a></div>");
}

fn tag(text: &str, clear_url: &str, sink: &mut RenderSink<'_>) {
    let attrs = AttrBag::new()
        .class(ElementKind::TAG.default_classes())
        .attr("href", clear_url)
        .data("livecell-navigate", "");
    sink.buf.push_static("<a");
    attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    sink.buf.push_escaped(text);
    sink.buf.push_static("</a>");
}

fn has_matching_inner_label(control_html: &str, label: &str) -> bool {
    let trimmed = label.trim();
    if trimmed.is_empty() || !control_html.contains("<label") {
        return false;
    }
    let mut needle = String::with_capacity(trimmed.len() + 9);
    needle.push('>');
    escape_text_into(&mut needle, trimmed);
    needle.push_str("</label>");
    control_html.contains(&needle)
}
