//! 一行的渲染：拖拽把手、展开按钮、行选择、单元格与行动作。树形子行的 `index` 为 None：
//! 拖拽重排只作用于根行，子行的把手列留空。

use super::Frame;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::table::column::{css_length, PreparedColumn, RecordLink, TableColumn};
use crate::sdui::table::inline::inline_button_attrs;
use crate::sdui::table::records::Record;
use crate::sdui::table::state::{RowCheckState, SET_TOGGLE};
use crate::sdui::{
    push_assets, render_with_assets, AttrBag, AttrBagExt, Lazy, RenderSink,
};
use serde_json::{json, Value};

pub(super) fn render(
    frame: &Frame<'_>,
    record: &Record,
    index: Option<usize>,
    depth: usize,
    sink: &mut RenderSink<'_>,
) {
    let check = frame
        .check_states
        .get(record.key())
        .copied()
        .unwrap_or(RowCheckState::Unchecked);
    let row_ctx = frame.ctx.for_record(record.value());
    let link = record_link(frame, &row_ctx, record);
    let mut row_attrs = AttrBag::new().class(ElementKind::TABLE_ROW.default_classes());
    if check == RowCheckState::Checked {
        row_attrs = row_attrs.aria("selected", "true");
    }
    if frame.tree {
        row_attrs = row_attrs.data("depth", depth.to_string());
    }
    if frame.added.contains(record.key()) {
        row_attrs = row_attrs.data("livecell-added", "");
    }
    row_attrs = row_attrs.data("livecell-key", format!("row:{}", record.key()));
    if frame.reorderable {
        if let Some(index) = index {
            row_attrs = draggable(row_attrs, index, record.key());
        }
    }
    sink.buf.push_static("<tr");
    row_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    let mut lead = 0;
    if frame.reorderable {
        match index {
            Some(index) => reorder_cell(frame, lead, index, record.key(), sink),
            None => {
                sink.buf.push_static("<td");
                frame
                    .lead(lead, ElementKind::TABLE_REORDER_HANDLE)
                    .write_to(sink.buf);
                sink.buf.push_static("></td>");
            }
        }
        lead += 1;
    }
    if frame.is_expandable() {
        expand_cell(frame, lead, record, sink);
        lead += 1;
    }
    if frame.table.rows.selectable {
        select_cell(frame, lead, record, check, sink);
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
        cell(frame, position, *column, &row_ctx, record, link, tree, sink);
    }
    if let Some(source) = &frame.table.rows.actions {
        let actions_name = format!("{}.{}", frame.field_root, record.key());
        let actions_ctx = row_ctx.for_field(&actions_name, row_ctx.state());
        let attributes = frame
            .actions_sticky()
            .styled(AttrBag::new().class(ElementKind::TABLE_CELL.default_classes()));
        sink.buf.push_static("<td");
        attributes.write_to(sink.buf);
        sink.buf.push_static("><div class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::TABLE_ROW_ACTIONS.default_classes());
        sink.buf.push_static("\">");
        source.get(&actions_ctx).render(&actions_ctx, sink);
        sink.buf.push_static("</div></td>");
    }
    sink.buf.push_static("</tr>");
}

/// `tree` 是首列在树里的深度：首列按深度缩进，并在内容前放展开按钮或等宽占位。
#[allow(clippy::too_many_arguments)]
fn cell(
    frame: &Frame<'_>,
    position: usize,
    column: &dyn TableColumn,
    ctx: &ClosureCtx<'_>,
    record: &Record,
    link: &RecordLink,
    tree: Option<usize>,
    sink: &mut RenderSink<'_>,
) {
    let chrome = column.column();
    let prepared =
        PreparedColumn::new(chrome, *ctx, record, &frame.field_root).with_record_link(link);
    let sticky = frame.sticky(position);
    let mut attrs = if let Some(depth) = tree {
        let indent = css_length(&frame.table.view.tree_indent).unwrap_or("1.25rem");
        let mut style = sticky.style.clone();
        style.push(format!(
            "padding-inline-start:calc(var(--kxed-table-cell-x) + {depth} * {indent})"
        ));
        sticky.apply(chrome.cell_attributes_with(ctx, &style))
    } else {
        sticky.apply(chrome.cell_attributes_with(ctx, &sticky.style))
    };
    let buffered_content = if frame.table.view.stack_narrow {
        attrs = attrs.data("label", frame.header_label(position));
        if frame.stack_title() == Some(position) {
            attrs = attrs.data("stack-title", "");
            None
        } else {
            let (html, assets) = render_with_assets(|s| {
                prepared.wrap_cell_tooltip(Lazy(|inner: &mut crate::RenderSink<'_>| column.cell(&prepared, inner)), s);
            });
            if html.is_empty() {
                // 没有内容的格子在卡片里不留列名，否则整张卡片多出一行只有标签的空白。
                attrs = attrs.data("stack-empty", "");
            }
            Some((html, assets))
        }
    } else {
        None
    };
    sink.buf.push_static("<td");
    attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    if tree.is_some() {
        tree_toggle(frame, record, sink);
    }
    if let Some(text) = &chrome.description_above {
        write_description(&text.get(ctx), sink);
    }
    if let Some((html, assets)) = buffered_content {
        sink.assets.extend_assets(&assets);
        sink.buf.push_raw(&html);
    } else {
        prepared.wrap_cell_tooltip(Lazy(|inner: &mut crate::RenderSink<'_>| column.cell(&prepared, inner)), sink);
    }
    if let Some(text) = &chrome.description_below {
        write_description(&text.get(ctx), sink);
    }
    sink.buf.push_static("</td>");
    push_assets(sink, &chrome.assets);
}

fn write_description(text: &str, sink: &mut RenderSink<'_>) {
    if text.is_empty() {
        return;
    }
    sink.buf.push_static("<div class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::TABLE_DESCRIPTION.default_classes());
    sink.buf.push_static("\">");
    sink.buf.push_escaped(text);
    sink.buf.push_static("</div>");
}

/// 展开意图 `{"$toggle": key}` 发到给定的展开集合；服务端在应用时解析并写回数组。
fn toggle_button(
    frame: &Frame<'_>,
    target: String,
    key: &str,
    open: bool,
    sink: &mut RenderSink<'_>,
) {
    let label = if open {
        &frame.row_labels.collapse
    } else {
        &frame.row_labels.expand
    };
    let attrs = AttrBag::new()
        .class(ElementKind::TABLE_TREE_TOGGLE.default_classes())
        .attr("type", "button")
        .aria("expanded", if open { "true" } else { "false" })
        .aria("label", label)
        .data("livecell-update", target)
        .data(
            "livecell-update-value",
            json!({ SET_TOGGLE: key }).to_string(),
        )
        .data("livecell-optimistic", "false");
    sink.buf.push_static("<button");
    attrs.write_to(sink.buf);
    sink.buf.push_static("></button>");
}

fn tree_toggle(frame: &Frame<'_>, record: &Record, sink: &mut RenderSink<'_>) {
    if !record.has_children() {
        let attrs = AttrBag::new()
            .class(ElementKind::TABLE_TREE_TOGGLE.default_classes())
            .aria("hidden", "true");
        sink.buf.push_static("<span");
        attrs.write_to(sink.buf);
        sink.buf.push_static("></span>");
        return;
    }
    let open = frame.state.is_expanded(record.key());
    toggle_button(
        frame,
        frame.state.expanded_target(),
        record.key(),
        open,
        sink,
    );
}

fn expand_cell(frame: &Frame<'_>, lead: u32, record: &Record, sink: &mut RenderSink<'_>) {
    let open = frame.state.is_detail_open(record.key());
    sink.buf.push_static("<td");
    frame.lead(lead, ElementKind::TABLE_CELL).write_to(sink.buf);
    sink.buf.push_static(">");
    toggle_button(frame, frame.state.details_target(), record.key(), open, sink);
    sink.buf.push_static("</td>");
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
fn draggable(row: AttrBag, index: usize, key: &str) -> AttrBag {
    row.attr("draggable", "true")
        .data("livecell-reorder-index", index.to_string())
        .data("livecell-reorder-key", key)
}

/// 拖拽之外还给一对上移下移按钮：只能拖的重排对键盘用户等于没有。
fn reorder_cell(
    frame: &Frame<'_>,
    lead: u32,
    index: usize,
    key: &str,
    sink: &mut RenderSink<'_>,
) {
    let last = frame.state.records().len().saturating_sub(1);
    let up = &frame.row_labels.move_up;
    let down = &frame.row_labels.move_down;
    let moves = |to: usize| json!([index, to, key]);
    sink.buf.push_static("<td");
    frame
        .lead(lead, ElementKind::TABLE_REORDER_HANDLE)
        .write_to(sink.buf);
    sink.buf.push_static(">");
    step(frame, up, moves(index.saturating_sub(1)), index > 0, sink);
    step(
        frame,
        down,
        moves(index.saturating_add(1)),
        index < last,
        sink,
    );
    sink.buf.push_static("</td>");
}

fn step(frame: &Frame<'_>, label: &str, params: Value, enabled: bool, sink: &mut RenderSink<'_>) {
    let attrs = if enabled {
        inline_button_attrs()
            .data("livecell-click", frame.state.reorder_action())
            .data("livecell-params", params.to_string())
    } else {
        AttrBag::new()
            .class(ElementKind::BUTTON.default_classes())
            .class(crate::sdui::schema::Color::Default.class())
            .class(crate::sdui::schema::Variant::Ghost.class().unwrap_or_default())
            .class(crate::sdui::table::inline::INLINE_ACTION)
            .boolean("disabled", true)
            .attr("type", "button")
    };
    sink.buf.push_static("<button");
    attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    sink.buf.push_escaped(label);
    sink.buf.push_static("</button>");
}

/// 普通表格的选择框按 array 形状回传：浏览器在 `data-livecell-field` 范围内收集同一条 model 上全部勾中的 value。树形表格改发切换意图，父子联动由服务端按应用时的树计算，半选渲染成 indeterminate。
fn select_cell(
    frame: &Frame<'_>,
    lead: u32,
    record: &Record,
    check: RowCheckState,
    sink: &mut RenderSink<'_>,
) {
    let mut control = AttrBag::new().class(ElementKind::CHECKBOX.default_classes());
    if frame.tree && check == RowCheckState::Mixed {
        control = control.aria("checked", "mixed");
    }
    control = control.aria("label", &frame.row_labels.select_row);
    if check == RowCheckState::Checked {
        control = control.boolean("checked", true);
    }
    if frame.tree {
        if check == RowCheckState::Mixed {
            control = control.data("livecell-indeterminate", "");
        }
        control = control
            .data("livecell-optimistic", "false")
            .data("livecell-update", frame.state.selected_target())
            .data(
                "livecell-update-value",
                json!({ SET_TOGGLE: record.key() }).to_string(),
            );
    } else {
        control = control
            .data("livecell-events", "change")
            .data("livecell-model", frame.state.selected_target())
            .data("livecell-value", "array");
    }
    control = control.attr("type", "checkbox").attr("value", record.key());
    sink.buf.push_static("<td");
    frame.lead(lead, ElementKind::TABLE_CELL).write_to(sink.buf);
    sink.buf.push_static("><input");
    control.write_to(sink.buf);
    sink.buf.push_static("></td>");
}
