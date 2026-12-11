//! 表头：列标题、排序链接、单列搜索、整页选择与全部展开。排序状态写在 `<th>` 的 `aria-sort` 上，屏幕阅读器与 CSS 三角读同一个来源。

use super::fixed::Sticky;
use super::head_groups;
use super::Frame;
use crate::sdui::overlay::hashed_key;
use crate::sdui::schema::{ElementKind, SchemaComponent};
use crate::sdui::table::column::Column;
use crate::sdui::table::inline::inline_button;
use crate::sdui::table::query::SortDirection;
use crate::sdui::table::state::{SELECT_PAGE, SET_ALL};
use crate::sdui::{
    Html, HtmlA, HtmlAttributes, HtmlButton, HtmlInput, HtmlSpan, HtmlTh, HtmlThead, HtmlTr,
    OverlayPlacement, ToHtml, Tooltip,
};
use serde_json::json;

pub(super) fn render(frame: &Frame<'_>) -> Html {
    let mut head = HtmlThead::new().class(ElementKind::TABLE_HEAD.default_classes());
    if let Some([group_row, leaf_row]) = head_groups::grouped_rows(frame) {
        head = head.child(group_row).child(leaf_row);
    } else {
        head = head.child(header_row(frame));
    }
    if let Some(row) = search_row(frame) {
        head = head.child(row);
    }
    head.to_html()
}

fn header_row(frame: &Frame<'_>) -> Html {
    let mut row = HtmlTr::new().class(ElementKind::TABLE_ROW.default_classes());
    for cell in leading_headers(frame, None) {
        row = row.child(cell);
    }
    for (position, column) in frame.columns.iter().enumerate() {
        row = row.child(header_cell(frame, position, column.column(), None));
    }
    if let Some(actions) = actions_header(frame, None) {
        row = row.child(actions);
    }
    row.to_html()
}

pub(super) fn leading_headers(frame: &Frame<'_>, rowspan: Option<u32>) -> Vec<Html> {
    let mut cells = Vec::new();
    let mut lead = 0;
    if frame.reorderable {
        cells.push(labelled_header(
            frame,
            lead,
            &frame.table.rows.reorder_label.get(&frame.ctx),
            rowspan,
        ));
        lead += 1;
    }
    if frame.is_expandable() {
        cells.push(expand_all(frame, lead, rowspan));
        lead += 1;
    }
    if frame.table.rows.selectable {
        cells.push(select_all(frame, lead, rowspan));
    }
    cells
}

pub(super) fn actions_header(frame: &Frame<'_>, rowspan: Option<u32>) -> Option<Html> {
    frame.table.rows.actions.as_ref()?;
    let label = frame.table.rows.actions_label.get(&frame.ctx);
    let mut cell = plain_header(frame.actions_sticky())
        .scope("col")
        .child(Html::text(&label));
    if let Some(span) = rowspan {
        cell = cell.rowspan(span);
    }
    if frame.has_content_sized_actions() {
        cell = cell.data("kxed-table-actions", "");
    }
    Some(cell.to_html())
}

fn plain_header(sticky: &Sticky) -> HtmlTh {
    HtmlTh::new().with_attributes(
        sticky
            .styled(HtmlAttributes::new().class(ElementKind::TABLE_HEADER_CELL.default_classes())),
    )
}

/// 单列搜索独占表头第二行：它属于列，放进第一行会挤掉列标题与排序链接；没有任何可见列启用列级搜索时不渲染空行。
fn search_row(frame: &Frame<'_>) -> Option<Html> {
    if !frame
        .columns
        .iter()
        .any(|column| column.column().searchable)
    {
        return None;
    }
    let mut row = HtmlTr::new().class(ElementKind::TABLE_ROW.default_classes());
    for index in 0..frame.leading() {
        row = row.child(
            HtmlTh::new()
                .with_attributes(frame.lead(index, ElementKind::TABLE_HEADER_CELL))
                .to_html(),
        );
    }
    let mut rendered_inputs = 0usize;
    for (position, column) in frame.columns.iter().enumerate() {
        let chrome = column.column();
        let mut cell = plain_header(frame.sticky(position));
        if chrome.searchable {
            rendered_inputs += 1;
            cell = cell.child(search_input(frame, position, chrome));
        }
        row = row.child(cell.to_html());
    }
    if rendered_inputs == 0 {
        return None;
    }
    if frame.table.rows.actions.is_some() {
        row = row.child(plain_header(frame.actions_sticky()).to_html());
    }
    Some(row.to_html())
}

fn search_input(frame: &Frame<'_>, position: usize, column: &Column) -> Html {
    let key = column.search_key();
    let label = frame.header_label(position);
    HtmlInput::new()
        .class(ElementKind::TABLE_SEARCH.default_classes())
        .r#type("search")
        .value(frame.state.query().column_search(key).unwrap_or_default())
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
        )
        .to_html()
}

pub(super) fn header_cell(
    frame: &Frame<'_>,
    position: usize,
    column: &Column,
    rowspan: Option<u32>,
) -> Html {
    let label = frame.header_label(position);
    let sticky = frame.sticky(position);
    let mut cell = HtmlTh::new()
        .with_attributes(sticky.apply(column.header_attributes_with(&frame.ctx, &sticky.style)))
        .scope("col");
    if let Some(span) = rowspan {
        cell = cell.rowspan(span);
    }
    if column.resizable {
        cell = cell.child(resize_handle(&column.name));
    }
    if !column.sortable {
        return cell.child(Html::text(label)).to_html();
    }
    let key = column.sort_key();
    let direction = frame.state.query().sort_direction(key);
    let priority = (frame.state.query().sorts().len() > 1)
        .then(|| frame.state.query().sort_priority(key))
        .flatten();
    // 排序走链接而不是按钮：单列点击切换主排序，Shift+点击走 data-kxed-multi-sort-url 组合排序。
    let mut link = HtmlA::new()
        .class(ElementKind::TABLE_SORT.default_classes())
        .href(frame.state.sort_url(key))
        .data("livecell-navigate", "")
        .data("kxed-multi-sort-url", frame.state.multi_sort_url(key))
        .child(Html::text(label));
    if let Some(rank) = priority {
        link = link.child(
            HtmlSpan::new()
                .class("kxed-sort-index")
                .aria("hidden", "true")
                .child(Html::text(&rank.to_string())),
        );
    }
    cell.aria("sort", direction.map_or("none", SortDirection::aria_sort))
        .child(link)
        .to_html()
}

fn resize_handle(name: &str) -> Html {
    HtmlSpan::new()
        .class("kxed-col-resize-handle")
        .data("kxed-col-resize", name)
        .aria("hidden", "true")
        .to_html()
}

fn sr_only(label: &str) -> Html {
    HtmlSpan::new()
        .class("kxed-sr-only")
        .child(Html::text(label))
        .to_html()
}

fn labelled_header(frame: &Frame<'_>, lead: u32, label: &str, rowspan: Option<u32>) -> Html {
    let mut cell = HtmlTh::new()
        .with_attributes(frame.lead(lead, ElementKind::TABLE_HEADER_CELL))
        .scope("col")
        .child(sr_only(label));
    if let Some(span) = rowspan {
        cell = cell.rowspan(span);
    }
    cell.to_html()
}

/// 全部展开发意图 `{"$all": true}`，在应用时取当时这一页全部行；全部收起发空数组。
fn expand_all(frame: &Frame<'_>, lead: u32, rowspan: Option<u32>) -> Html {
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
    let mut cell = HtmlTh::new()
        .with_attributes(frame.lead(lead, ElementKind::TABLE_HEADER_CELL))
        .scope("col")
        .child(intent_button(
            &label.get(&frame.ctx),
            all_open,
            &target,
            &next,
        ));
    if let Some(span) = rowspan {
        cell = cell.rowspan(span);
    }
    cell.to_html()
}

/// 全选需要通知 TableState 解除失效标记，不能使用只写 store 的框架字段动作。全选发意图 `{"$page": true}`，TableState 在应用时取那一刻已经取回的全部行（树形表格含子行）；清空发空数组。
fn select_all(frame: &Frame<'_>, lead: u32, rowspan: Option<u32>) -> Html {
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
    let mut control = HtmlButton::new()
        .class("kxed-table-select-all")
        .r#type("button")
        .attr("role", "checkbox")
        .aria("checked", state)
        .aria("label", label.as_str())
        .data("livecell-update", frame.state.selected_target())
        .data("livecell-update-value", next.to_string())
        .data("livecell-optimistic", "false")
        .child(
            HtmlSpan::new()
                .class("kxed-sr-only")
                .child(Html::text(&label)),
        );
    if records.is_empty() {
        control = control.disabled();
    }
    let mut cell = HtmlTh::new()
        .with_attributes(frame.lead(lead, ElementKind::TABLE_HEADER_CELL))
        .scope("col")
        .child(
            Tooltip::html(label, control.to_html())
                .key(format!("select-all-{}", hashed_key(&frame.field_root)))
                .placement(OverlayPlacement::End)
                .render_schema(&frame.ctx),
        );
    if let Some(span) = rowspan {
        cell = cell.rowspan(span);
    }
    cell.to_html()
}

/// 发一次字段意图的按钮。意图经 `data-livecell-update` 送到组件 event，由 TableState 在应用时解析。
pub(super) fn intent_button(
    label: &str,
    pressed: bool,
    target: &str,
    value: &serde_json::Value,
) -> Html {
    inline_button()
        .aria("pressed", if pressed { "true" } else { "false" })
        .data("livecell-update", target)
        .data("livecell-update-value", value.to_string())
        .data("livecell-optimistic", "false")
        .child(Html::text(label))
        .to_html()
}
