//! 表头：列标题、排序链接与整页选择。排序状态写在 `<th>` 的 `aria-sort` 上，
//! 屏幕阅读器与 CSS 三角读同一个来源。

use super::Frame;
use crate::schema::{Color, ElementKind, Size, Variant};
use crate::table::column::Column;
use crate::table::query::SortDirection;
use crate::{Html, HtmlA, HtmlButton, HtmlSpan, HtmlTh, HtmlThead, HtmlTr, ToHtml};
use serde_json::{json, Value};

pub(super) fn render(frame: &Frame<'_>) -> Html {
    let mut row = HtmlTr::new().class(ElementKind::TABLE_ROW.default_classes());
    if frame.table.selectable {
        row = row.child(select_all(frame));
    }
    for column in &frame.columns {
        row = row.child(header_cell(frame, column.column()));
    }
    if frame.table.row_actions.is_some() {
        row = row.child(actions_header(frame));
    }
    HtmlThead::new()
        .class(ElementKind::TABLE_HEAD.default_classes())
        .child(row)
        .to_html()
}

fn header_cell(frame: &Frame<'_>, column: &Column) -> Html {
    let label = column.header_label(&frame.ctx);
    let cell = HtmlTh::new()
        .with_attributes(column.header_attributes(&frame.ctx))
        .scope("col");
    if !column.sortable {
        return cell.child(Html::text(&label)).to_html();
    }
    let key = column.sort_key();
    let direction = frame.state.query().sort_direction(key);
    // 排序走链接而不是按钮：排序键是可分享、可回退、可粘贴的状态，一次点击换一个
    // 地址，浏览器回退与换进程重挂之后都能从 URL 重建出同一个排序。
    let link = HtmlA::new()
        .class(ElementKind::TABLE_SORT.default_classes())
        .href(frame.state.sort_url(key))
        .data("livewire-navigate", "")
        .child(Html::text(&label));
    cell.aria("sort", direction.map_or("none", SortDirection::aria_sort))
        .child(link)
        .to_html()
}

fn actions_header(frame: &Frame<'_>) -> Html {
    HtmlTh::new()
        .class(ElementKind::TABLE_HEADER_CELL.default_classes())
        .scope("col")
        .child(
            HtmlSpan::new()
                .class("kxed-sr-only")
                .child(Html::text(&frame.table.row_actions_label.get(&frame.ctx))),
        )
        .to_html()
}

/// 整页选择走一次 `$field.select`：它直接写 field store，选中集合不改变查询，
/// 组件因此不必为一次勾选重新取数。
fn select_all(frame: &Frame<'_>) -> Html {
    let records = frame.state.records();
    let all_selected = !records.is_empty()
        && records
            .iter()
            .all(|record| frame.selected.iter().any(|key| key == record.key()));
    let next: Vec<Value> = if all_selected {
        Vec::new()
    } else {
        records
            .iter()
            .map(|record| Value::from(record.key()))
            .collect()
    };
    let label = if all_selected {
        frame.table.clear_selection_label.get(&frame.ctx)
    } else {
        frame.table.select_all_label.get(&frame.ctx)
    };
    let params = json!([frame.state.selected_path(), next]);
    let button = HtmlButton::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Gray.class())
        .class(Size::Small.class())
        .class(Variant::Ghost.class().unwrap_or_default())
        .r#type("button")
        .aria("pressed", if all_selected { "true" } else { "false" })
        .data("livewire-click", crate::FIELD_SELECT)
        .data(
            "livewire-params",
            serde_json::to_string(&params).expect("select-all params serialize"),
        )
        .child(Html::text(&label));
    HtmlTh::new()
        .class(ElementKind::TABLE_HEADER_CELL.default_classes())
        .scope("col")
        .child(button)
        .to_html()
}
