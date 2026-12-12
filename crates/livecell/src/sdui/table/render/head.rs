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
    let class = ElementKind::TABLE_HEAD.default_classes();
    let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        if !head_groups::grouped_rows(frame, s) {
            header_row(frame, s);
        }
        search_row(frame, s);
    });
    sink.render(crate::view! {
        <thead class={class}>{&body}</thead>
    });
}

fn header_row(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let class = ElementKind::TABLE_ROW.default_classes();
    let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        leading_headers(frame, None, s);
        for (position, column) in frame.columns.iter().enumerate() {
            header_cell(frame, position, column.column(), None, s);
        }
        actions_header(frame, None, s);
    });
    sink.render(crate::view! {
        <tr class={class}>{&body}</tr>
    });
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
    sink.render(crate::view! {
        <th ..&attrs>{&label}</th>
    });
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
    let row_class = ElementKind::TABLE_ROW.default_classes();
    let leading_cells: Vec<AttrBag> = (0..frame.leading())
        .map(|index| frame.lead(index, ElementKind::TABLE_HEADER_CELL))
        .collect();
    let actions_attrs = frame
        .table
        .rows
        .actions
        .is_some()
        .then(|| plain_header_attrs(frame.actions_sticky()));
    let actions_ref = actions_attrs.as_ref();
    let col_cells = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        for (position, column) in frame.columns.iter().enumerate() {
            let chrome = column.column();
            let attrs = plain_header_attrs(frame.sticky(position));
            let body = crate::Lazy::new(|inner: &mut RenderSink<'_>| {
                if chrome.searchable {
                    search_input(frame, position, chrome, inner);
                }
            });
            s.render(crate::view! {
                <th ..&attrs>{&body}</th>
            });
        }
    });
    sink.render(crate::view! {
        <tr class={row_class}>
            @for (idx, attrs) in leading_cells.iter().enumerate() key=idx {
                <th ..attrs></th>
            }
            {&col_cells}
            @if let Some(attrs) = actions_ref {
                <th ..attrs></th>
            }
        </tr>
    });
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
    sink.render(crate::view! {
        <input ..&attrs>
    });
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
    let resizable = column.resizable;
    let col_name = column.name.as_str();
    if !column.sortable {
        sink.render(crate::view! {
            <th ..&attrs>
                @if resizable {
                    <span class="kxed-col-resize-handle" data-kxed-col-resize={col_name} aria-hidden="true"></span>
                }
                {label}
            </th>
        });
        return;
    }
    let key = column.sort_key();
    let direction = frame.state.query().sort_direction(key);
    let priority = (frame.state.query().sorts().len() > 1)
        .then(|| frame.state.query().sort_priority(key))
        .flatten();
    attrs = attrs.aria("sort", direction.map_or("none", SortDirection::aria_sort));
    // 排序走链接而不是按钮：单列点击切换主排序，Shift+点击走 data-kxed-multi-sort-url 组合排序。
    let link_attrs = AttrBag::new()
        .class(ElementKind::TABLE_SORT.default_classes())
        .data("kxed-multi-sort-url", frame.state.multi_sort_url(key))
        .data("livecell-navigate", "")
        .attr("href", frame.state.sort_url(key));
    sink.render(crate::view! {
        <th ..&attrs>
            @if resizable {
                <span class="kxed-col-resize-handle" data-kxed-col-resize={col_name} aria-hidden="true"></span>
            }
            <a ..&link_attrs>
                {label}
                @if let Some(rank) = priority {
                    <span class="kxed-sort-index" aria-hidden="true">{rank}</span>
                }
            </a>
        </th>
    });
}

fn sr_only(label: &str, sink: &mut RenderSink<'_>) {
    sink.render(crate::view! {
        <span class="kxed-sr-only">{label}</span>
    });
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
    let body = crate::Lazy::new(|s: &mut RenderSink<'_>| sr_only(label, s));
    sink.render(crate::view! {
        <th ..&attrs>{&body}</th>
    });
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
    let label_text = label.get(&frame.ctx);
    let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        intent_button(&label_text, all_open, &target, &next, s);
    });
    sink.render(crate::view! {
        <th ..&attrs>{&body}</th>
    });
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
        let inner = crate::Lazy::new(|inner_sink: &mut RenderSink<'_>| sr_only(&label, inner_sink));
        s.render(crate::view! {
            <button ..&control_attrs>{&inner}</button>
        });
    });
    let mut attrs = frame
        .lead(lead, ElementKind::TABLE_HEADER_CELL)
        .attr("scope", "col");
    if let Some(span) = rowspan {
        attrs = attrs.attr("rowspan", span.to_string());
    }
    let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        Tooltip::raw_html(label.clone(), control_html.clone())
            .key(format!("select-all-{}", hashed_key(&frame.field_root)))
            .placement(OverlayPlacement::End)
            .render_schema(&frame.ctx, s);
    });
    sink.render(crate::view! {
        <th ..&attrs>{&body}</th>
    });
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
    sink.render(crate::view! {
        <button ..&attrs>{label}</button>
    });
}
