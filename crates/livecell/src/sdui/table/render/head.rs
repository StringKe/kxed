//! 表头：列标题、排序链接、单列搜索、整页选择与全部展开。排序状态写在 `<th>` 的 `aria-sort` 上，屏幕阅读器与 CSS 三角读同一个来源。

use super::fixed::Sticky;
use super::head_groups;
use super::Frame;
use crate::sdui::overlay::hashed_key;
use crate::sdui::schema::{ElementKind, SchemaComponent};
use crate::sdui::table::column::Column;
use crate::sdui::table::inline::inline_button_attrs;
use crate::sdui::table::query::SortDirection;
use crate::sdui::table::state::{SELECT_PAGE, SET_ALL};
use crate::sdui::{render_to_string, AttrBag, AttrBagExt, OverlayPlacement, RenderSink, Tooltip};
use serde_json::json;

pub(super) fn render(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    sink.buf.push_static("<thead class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::TABLE_HEAD.default_classes());
    sink.buf.push_static("\">");
    if !head_groups::grouped_rows(frame, sink) {
        header_row(frame, sink);
    }
    search_row(frame, sink);
    sink.buf.push_static("</thead>");
}

fn header_row(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    sink.buf.push_static("<tr class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::TABLE_ROW.default_classes());
    sink.buf.push_static("\">");
    leading_headers(frame, None, sink);
    for (position, column) in frame.columns.iter().enumerate() {
        header_cell(frame, position, column.column(), None, sink);
    }
    actions_header(frame, None, sink);
    sink.buf.push_static("</tr>");
}

pub(super) fn leading_headers(
    frame: &Frame<'_>,
    rowspan: Option<u32>,
    sink: &mut RenderSink<'_>,
) {
    let mut lead = 0;
    if frame.reorderable {
        labelled_header(
            frame,
            lead,
            &frame.table.rows.reorder_label.get(&frame.ctx),
            rowspan,
            sink,
        );
        lead += 1;
    }
    if frame.is_expandable() {
        expand_all(frame, lead, rowspan, sink);
        lead += 1;
    }
    if frame.table.rows.selectable {
        select_all(frame, lead, rowspan, sink);
    }
}

pub(super) fn actions_header(
    frame: &Frame<'_>,
    rowspan: Option<u32>,
    sink: &mut RenderSink<'_>,
) {
    if frame.table.rows.actions.is_none() {
        return;
    }
    let label = frame.table.rows.actions_label.get(&frame.ctx);
    let mut attrs = plain_header_attrs(frame.actions_sticky()).attr("scope", "col");
    if let Some(span) = rowspan {
        attrs = attrs.attr("rowspan", span.to_string());
    }
    if frame.has_content_sized_actions() {
        attrs = attrs.data("kxed-table-actions", "");
    }
    sink.buf.push_static("<th");
    attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    sink.buf.push_escaped(&label);
    sink.buf.push_static("</th>");
}

fn plain_header_attrs(sticky: &Sticky) -> AttrBag {
    sticky.styled(AttrBag::new().class(ElementKind::TABLE_HEADER_CELL.default_classes()))
}

/// 单列搜索独占表头第二行：它属于列，放进第一行会挤掉列标题与排序链接；没有任何可见列启用列级搜索时不渲染空行。
fn search_row(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    if !frame
        .columns
        .iter()
        .any(|column| column.column().searchable)
    {
        return;
    }
    sink.buf.push_static("<tr class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::TABLE_ROW.default_classes());
    sink.buf.push_static("\">");
    for index in 0..frame.leading() {
        sink.buf.push_static("<th");
        frame
            .lead(index, ElementKind::TABLE_HEADER_CELL)
            .write_to(sink.buf);
        sink.buf.push_static("></th>");
    }
    for (position, column) in frame.columns.iter().enumerate() {
        let chrome = column.column();
        sink.buf.push_static("<th");
        plain_header_attrs(frame.sticky(position)).write_to(sink.buf);
        sink.buf.push_static(">");
        if chrome.searchable {
            search_input(frame, position, chrome, sink);
        }
        sink.buf.push_static("</th>");
    }
    if frame.table.rows.actions.is_some() {
        sink.buf.push_static("<th");
        plain_header_attrs(frame.actions_sticky()).write_to(sink.buf);
        sink.buf.push_static("></th>");
    }
    sink.buf.push_static("</tr>");
}

fn search_input(frame: &Frame<'_>, position: usize, column: &Column, sink: &mut RenderSink<'_>) {
    let key = column.search_key();
    let label = frame.header_label(position);
    let attrs = AttrBag::new()
        .class(ElementKind::TABLE_SEARCH.default_classes())
        .attr("type", "search")
        .attr(
            "value",
            frame.state.query().column_search(key).unwrap_or_default(),
        )
        .aria("label", label)
        .data("livecell-model", frame.state.column_search_target(key))
        .data("livecell-events", "input")
        .data(
            "livecell-debounce",
            frame
                .table
                .toolbar
                .column_search_debounce
                .as_millis()
                .to_string(),
        );
    sink.buf.push_static("<input");
    attrs.write_to(sink.buf);
    sink.buf.push_static(">");
}

pub(super) fn header_cell(
    frame: &Frame<'_>,
    position: usize,
    column: &Column,
    rowspan: Option<u32>,
    sink: &mut RenderSink<'_>,
) {
    let label = frame.header_label(position);
    let sticky = frame.sticky(position);
    let mut attrs = sticky
        .apply(column.header_attributes_with(&frame.ctx, &sticky.style))
        .attr("scope", "col");
    if let Some(span) = rowspan {
        attrs = attrs.attr("rowspan", span.to_string());
    }
    if !column.sortable {
        sink.buf.push_static("<th");
        attrs.write_to(sink.buf);
        sink.buf.push_static(">");
        if column.resizable {
            resize_handle(&column.name, sink);
        }
        sink.buf.push_escaped(label);
        sink.buf.push_static("</th>");
        return;
    }
    let key = column.sort_key();
    let direction = frame.state.query().sort_direction(key);
    let priority = (frame.state.query().sorts().len() > 1)
        .then(|| frame.state.query().sort_priority(key))
        .flatten();
    attrs = attrs.aria("sort", direction.map_or("none", SortDirection::aria_sort));
    sink.buf.push_static("<th");
    attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    if column.resizable {
        resize_handle(&column.name, sink);
    }
    // 排序走链接而不是按钮：单列点击切换主排序，Shift+点击走 data-kxed-multi-sort-url 组合排序。
    let link_attrs = AttrBag::new()
        .class(ElementKind::TABLE_SORT.default_classes())
        .data("kxed-multi-sort-url", frame.state.multi_sort_url(key))
        .data("livecell-navigate", "")
        .attr("href", frame.state.sort_url(key));
    sink.buf.push_static("<a");
    link_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    sink.buf.push_escaped(label);
    if let Some(rank) = priority {
        sink.buf
            .push_static("<span class=\"kxed-sort-index\" aria-hidden=\"true\">");
        sink.buf.push_usize(rank);
        sink.buf.push_static("</span>");
    }
    sink.buf.push_static("</a></th>");
}

fn resize_handle(name: &str, sink: &mut RenderSink<'_>) {
    let attrs = AttrBag::new()
        .class("kxed-col-resize-handle")
        .data("kxed-col-resize", name)
        .aria("hidden", "true");
    sink.buf.push_static("<span");
    attrs.write_to(sink.buf);
    sink.buf.push_static("></span>");
}

fn sr_only(label: &str, sink: &mut RenderSink<'_>) {
    sink.buf.push_static("<span class=\"kxed-sr-only\">");
    sink.buf.push_escaped(label);
    sink.buf.push_static("</span>");
}

fn labelled_header(
    frame: &Frame<'_>,
    lead: u32,
    label: &str,
    rowspan: Option<u32>,
    sink: &mut RenderSink<'_>,
) {
    let mut attrs = frame
        .lead(lead, ElementKind::TABLE_HEADER_CELL)
        .attr("scope", "col");
    if let Some(span) = rowspan {
        attrs = attrs.attr("rowspan", span.to_string());
    }
    sink.buf.push_static("<th");
    attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    sr_only(label, sink);
    sink.buf.push_static("</th>");
}

/// 全部展开发意图 `{"$all": true}`，在应用时取当时这一页全部行；全部收起发空数组。
fn expand_all(frame: &Frame<'_>, lead: u32, rowspan: Option<u32>, sink: &mut RenderSink<'_>) {
    let loaded = frame.state.loaded_records();
    let all_open = !loaded.is_empty()
        && loaded
            .iter()
            .all(|record| frame.state.is_detail_open(record.key()));
    let (next, label) = if all_open {
        (json!([]), &frame.table.view.collapse_all_label)
    } else {
        (json!({ SET_ALL: true }), &frame.table.view.expand_all_label)
    };
    let target = frame.state.details_target();
    let mut attrs = frame
        .lead(lead, ElementKind::TABLE_HEADER_CELL)
        .attr("scope", "col");
    if let Some(span) = rowspan {
        attrs = attrs.attr("rowspan", span.to_string());
    }
    sink.buf.push_static("<th");
    attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    intent_button(&label.get(&frame.ctx), all_open, &target, &next, sink);
    sink.buf.push_static("</th>");
}

/// 全选需要通知 TableState 解除失效标记，不能使用只写 store 的框架字段动作。全选发意图 `{"$page": true}`，TableState 在应用时取那一刻已经取回的全部行（树形表格含子行）；清空发空数组。
fn select_all(frame: &Frame<'_>, lead: u32, rowspan: Option<u32>, sink: &mut RenderSink<'_>) {
    let records = frame.state.loaded_records();
    let all_selected = !records.is_empty()
        && records
            .iter()
            .all(|record| frame.selected.iter().any(|key| key == record.key()));
    let next = if all_selected {
        json!([])
    } else {
        json!({ SELECT_PAGE: true })
    };
    let label = if all_selected {
        frame.table.rows.clear_selection_label.get(&frame.ctx)
    } else {
        frame.table.rows.select_all_label.get(&frame.ctx)
    };
    let partial = !all_selected
        && records
            .iter()
            .any(|record| frame.selected.iter().any(|key| key == record.key()));
    let state = if all_selected {
        "true"
    } else if partial {
        "mixed"
    } else {
        "false"
    };
    let mut control_attrs = AttrBag::new()
        .class("kxed-table-select-all")
        .attr("type", "button")
        .attr("role", "checkbox")
        .aria("checked", state)
        .aria("label", label.as_str())
        .data("livecell-update", frame.state.selected_target())
        .data("livecell-update-value", next.to_string())
        .data("livecell-optimistic", "false");
    if records.is_empty() {
        control_attrs = control_attrs.boolean("disabled", true);
    }
    let control_html = render_to_string(|s| {
        s.buf.push_static("<button");
        control_attrs.write_to(s.buf);
        s.buf.push_static(">");
        sr_only(&label, s);
        s.buf.push_static("</button>");
    });
    let mut attrs = frame
        .lead(lead, ElementKind::TABLE_HEADER_CELL)
        .attr("scope", "col");
    if let Some(span) = rowspan {
        attrs = attrs.attr("rowspan", span.to_string());
    }
    sink.buf.push_static("<th");
    attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    Tooltip::raw_html(label, control_html)
        .key(format!("select-all-{}", hashed_key(&frame.field_root)))
        .placement(OverlayPlacement::End)
        .render_schema(&frame.ctx, sink);
    sink.buf.push_static("</th>");
}

/// 发一次字段意图的按钮。意图经 `data-livecell-update` 送到组件 event，由 TableState 在应用时解析。
pub(super) fn intent_button(
    label: &str,
    pressed: bool,
    target: &str,
    value: &serde_json::Value,
    sink: &mut RenderSink<'_>,
) {
    let attrs = inline_button_attrs()
        .aria("pressed", if pressed { "true" } else { "false" })
        .data("livecell-update", target)
        .data("livecell-update-value", value.to_string())
        .data("livecell-optimistic", "false");
    sink.buf.push_static("<button");
    attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    sink.buf.push_escaped(label);
    sink.buf.push_static("</button>");
}
