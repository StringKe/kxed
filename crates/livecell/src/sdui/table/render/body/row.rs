//! 一行的渲染：拖拽把手、展开按钮、行选择、单元格与行动作。树形子行的 `index` 为 None：
//! 拖拽重排只作用于根行，子行的把手列留空。

use super::Frame;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::table::column::{css_length, PreparedColumn, RecordLink, TableColumn};
use crate::sdui::table::inline::inline_button;
use crate::sdui::table::records::Record;
use crate::sdui::table::state::{RowCheckState, SET_TOGGLE};
use crate::sdui::{Html, HtmlButton, HtmlDiv, HtmlInput, HtmlSpan, HtmlTd, HtmlTr, ToHtml};
use serde_json::{json, Value};

pub(super) fn render(
    frame: &Frame<'_>,
    record: &Record,
    index: Option<usize>,
    depth: usize,
) -> Html {
    let check = frame
        .check_states
        .get(record.key())
        .copied()
        .unwrap_or(RowCheckState::Unchecked);
    let row_ctx = frame.ctx.for_record(record.value());
    let link = record_link(frame, &row_ctx, record);
    let mut row = HtmlTr::new()
        .class(ElementKind::TABLE_ROW.default_classes())
        .data("livecell-key", format!("row:{}", record.key()));
    if frame.tree {
        row = row.data("depth", depth.to_string());
    }
    if check == RowCheckState::Checked {
        row = row.aria("selected", "true");
    }
    if frame.added.contains(record.key()) {
        row = row.data("livecell-added", "");
    }
    let mut lead = 0;
    if frame.reorderable {
        row = match index {
            Some(index) => draggable(row, index, record.key()).child(reorder_cell(
                frame,
                lead,
                index,
                record.key(),
            )),
            None => row.child(
                HtmlTd::new().with_attributes(frame.lead(lead, ElementKind::TABLE_REORDER_HANDLE)),
            ),
        };
        lead += 1;
    }
    if frame.is_expandable() {
        row = row.child(expand_cell(frame, lead, record));
        lead += 1;
    }
    if frame.table.rows.selectable {
        row = row.child(select_cell(frame, lead, record, check));
    }
    // 整行点击行为只落在标题列上：其余列是正文色的纯文本，不是一整行蓝色链接。
    let title = frame.stack_title();
    let plain = RecordLink::default();
    for (position, column) in frame.columns.iter().enumerate() {
        let tree = (frame.tree && position == 0).then_some(depth);
        let link = if Some(position) == title {
            &link
        } else {
            &plain
        };
        row = row.child(cell(frame, position, *column, &row_ctx, record, link, tree));
    }
    if let Some(source) = &frame.table.rows.actions {
        let actions_name = format!("{}.{}", frame.field_root, record.key());
        let actions_ctx = row_ctx.for_field(&actions_name, row_ctx.state());
        let attributes = frame.actions_sticky().styled(
            crate::sdui::HtmlAttributes::new().class(ElementKind::TABLE_CELL.default_classes()),
        );
        row = row.child(
            HtmlTd::new().with_attributes(attributes).child(
                HtmlDiv::new()
                    .class(ElementKind::TABLE_ROW_ACTIONS.default_classes())
                    .child(source.get(&actions_ctx).render(&actions_ctx)),
            ),
        );
    }
    row.to_html()
}

/// `tree` 是首列在树里的深度：首列按深度缩进，并在内容前放展开按钮或等宽占位。
fn cell(
    frame: &Frame<'_>,
    position: usize,
    column: &dyn TableColumn,
    ctx: &ClosureCtx<'_>,
    record: &Record,
    link: &RecordLink,
    tree: Option<usize>,
) -> Html {
    let chrome = column.column();
    let prepared =
        PreparedColumn::new(chrome, *ctx, record, &frame.field_root).with_record_link(link);
    let sticky = frame.sticky(position);
    let mut style = sticky.style.clone();
    if let Some(depth) = tree {
        let indent = css_length(&frame.table.view.tree_indent).unwrap_or("1.25rem");
        style.push(format!(
            "padding-inline-start:calc(var(--kxed-table-cell-x) + {depth} * {indent})"
        ));
    }
    let mut cell =
        HtmlTd::new().with_attributes(sticky.apply(chrome.cell_attributes_with(ctx, &style)));
    let content = prepared.wrap_cell_tooltip(column.cell(&prepared));
    if frame.table.view.stack_narrow {
        cell = cell.data("label", chrome.header_label(&frame.ctx));
        if frame.stack_title() == Some(position) {
            cell = cell.data("stack-title", "");
        } else if content.__rendered().is_empty() {
            // 没有内容的格子在卡片里不留列名，否则整张卡片多出一行只有标签的空白。
            cell = cell.data("stack-empty", "");
        }
    }
    if tree.is_some() {
        cell = cell.child(tree_toggle(frame, record));
    }
    if let Some(text) = &chrome.description_above {
        cell = append_description(cell, &text.get(ctx));
    }
    cell = cell.child(content);
    if let Some(text) = &chrome.description_below {
        cell = append_description(cell, &text.get(ctx));
    }
    cell.to_html().with_assets(&chrome.assets)
}

fn append_description(cell: HtmlTd, text: &str) -> HtmlTd {
    if text.is_empty() {
        return cell;
    }
    cell.child(
        HtmlDiv::new()
            .class(ElementKind::TABLE_DESCRIPTION.default_classes())
            .child(Html::text(text)),
    )
}

/// 展开意图 `{"$toggle": key}` 发到给定的展开集合；服务端在应用时解析并写回数组。
fn toggle_button(frame: &Frame<'_>, target: String, key: &str, open: bool) -> Html {
    let label = if open {
        frame.table.view.collapse_label.get(&frame.ctx)
    } else {
        frame.table.view.expand_label.get(&frame.ctx)
    };
    HtmlButton::new()
        .class(ElementKind::TABLE_TREE_TOGGLE.default_classes())
        .r#type("button")
        .aria("expanded", if open { "true" } else { "false" })
        .aria("label", label)
        .data("livecell-update", target)
        .data(
            "livecell-update-value",
            json!({ SET_TOGGLE: key }).to_string(),
        )
        .data("livecell-optimistic", "false")
        .to_html()
}

fn tree_toggle(frame: &Frame<'_>, record: &Record) -> Html {
    if !record.has_children() {
        return HtmlSpan::new()
            .class(ElementKind::TABLE_TREE_TOGGLE.default_classes())
            .aria("hidden", "true")
            .to_html();
    }
    let open = frame.state.is_expanded(record.key());
    toggle_button(frame, frame.state.expanded_target(), record.key(), open)
}

fn expand_cell(frame: &Frame<'_>, lead: u32, record: &Record) -> Html {
    let open = frame.state.is_detail_open(record.key());
    HtmlTd::new()
        .with_attributes(frame.lead(lead, ElementKind::TABLE_CELL))
        .child(toggle_button(
            frame,
            frame.state.details_target(),
            record.key(),
            open,
        ))
        .to_html()
}

/// 整行点击行为：URL 优先于动作，能写成地址的行为要保持可分享、可回退。
fn record_link(frame: &Frame<'_>, ctx: &ClosureCtx<'_>, record: &Record) -> RecordLink {
    let rows = &frame.table.rows;
    if let Some(url) = &rows.record_url {
        let url = url.get(ctx);
        if !url.is_empty() {
            let skeleton = match &rows.record_skeleton_by {
                Some(by) => Some(by.get(ctx)),
                None => rows.record_skeleton,
            };
            return RecordLink::url(&url, rows.record_url_new_tab).with_skeleton(skeleton);
        }
    }
    let Some(action) = &rows.record_action else {
        return RecordLink::default();
    };
    let action = action.get(ctx);
    if action.is_empty() {
        return RecordLink::default();
    }
    let params = match &rows.record_arguments {
        Some(arguments) => arguments.get(ctx),
        None => vec![Value::from(record.key())],
    };
    RecordLink::action(action, &params)
}

/// 落点由 runtime 的 `data-livecell-reorder` 在 drop 时读出，以与上下移按钮相同的 `[起点, 落点, key]` 调用重排动作；服务端按 key 在应用时的这一页里找行。
fn draggable(row: HtmlTr, index: usize, key: &str) -> HtmlTr {
    row.attr("draggable", "true")
        .data("livecell-reorder-index", index.to_string())
        .data("livecell-reorder-key", key)
}

/// 拖拽之外还给一对上移下移按钮：只能拖的重排对键盘用户等于没有。
fn reorder_cell(frame: &Frame<'_>, lead: u32, index: usize, key: &str) -> Html {
    let last = frame.state.records().len().saturating_sub(1);
    let up = frame.table.rows.move_up_label.get(&frame.ctx);
    let down = frame.table.rows.move_down_label.get(&frame.ctx);
    let moves = |to: usize| json!([index, to, key]);
    HtmlTd::new()
        .with_attributes(frame.lead(lead, ElementKind::TABLE_REORDER_HANDLE))
        .child(step(frame, &up, moves(index.saturating_sub(1)), index > 0))
        .child(step(
            frame,
            &down,
            moves(index.saturating_add(1)),
            index < last,
        ))
        .to_html()
}

fn step(frame: &Frame<'_>, label: &str, params: Value, enabled: bool) -> Html {
    let mut button = inline_button().child(Html::text(label));
    if enabled {
        button = button
            .data("livecell-click", frame.state.reorder_action())
            .data("livecell-params", params.to_string());
    } else {
        button = button.disabled();
    }
    button.to_html()
}

/// 普通表格的选择框按 array 形状回传：浏览器在 `data-livecell-field` 范围内收集同一条 model 上全部勾中的 value。树形表格改发切换意图，父子联动由服务端按应用时的树计算，半选渲染成 indeterminate。
fn select_cell(frame: &Frame<'_>, lead: u32, record: &Record, check: RowCheckState) -> Html {
    let mut control = HtmlInput::new()
        .class(ElementKind::CHECKBOX.default_classes())
        .r#type("checkbox")
        .value(record.key())
        .aria("label", frame.table.rows.select_row_label.get(&frame.ctx));
    if frame.tree {
        control = control
            .data("livecell-update", frame.state.selected_target())
            .data(
                "livecell-update-value",
                json!({ SET_TOGGLE: record.key() }).to_string(),
            )
            .data("livecell-optimistic", "false");
        if check == RowCheckState::Mixed {
            control = control
                .aria("checked", "mixed")
                .data("livecell-indeterminate", "");
        }
    } else {
        control = control
            .data("livecell-model", frame.state.selected_target())
            .data("livecell-value", "array")
            .data("livecell-events", "change");
    }
    if check == RowCheckState::Checked {
        control = control.checked();
    }
    HtmlTd::new()
        .with_attributes(frame.lead(lead, ElementKind::TABLE_CELL))
        .child(control)
        .to_html()
}
