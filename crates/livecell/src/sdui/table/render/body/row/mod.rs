//! 一行的渲染：拖拽把手、展开按钮、行选择、单元格与行动作。树形子行的 `index` 为 None：
//! 拖拽重排只作用于根行，子行的把手列留空。

mod controls;

use super::Frame;
use crate::sdui::schema::{ClosureCtx, ElementKind, PositionDefault};
use crate::sdui::table::column::{PreparedColumn, RecordLink, TableColumn, css_length};
use crate::sdui::table::records::Record;
use crate::sdui::table::render::title::assert_row_entry;
use crate::sdui::table::state::RowCheckState;
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink};
use controls::{
    expand_cell, record_link, reorder_cell, select_cell, tree_toggle, write_lead_td_open,
};

pub(super) fn render(
    frame: &Frame<'_>,
    record: &Record,
    index: Option<usize>,
    depth: usize,
    (posinset, setsize): (u64, Option<u64>),
    expanded: bool,
    sink: &mut RenderSink<'_>,
) {
    let key = record.key();
    let check = if frame.check_states.is_empty() {
        RowCheckState::Unchecked
    } else {
        frame
            .check_states
            .get(key)
            .copied()
            .unwrap_or(RowCheckState::Unchecked)
    };
    let row_ctx = frame.ctx.for_record(record.value());
    let link = if frame.table.rows.record_url.is_some() || frame.table.rows.record_action.is_some()
    {
        record_link(frame, &row_ctx, record)
    } else {
        RecordLink::default()
    };
    if cfg!(debug_assertions) && !link.is_empty() {
        assert_row_entry(frame, &row_ctx, record);
    }
    let title = frame.stack_title();
    let titled = title.map(|position| {
        PreparedColumn::new(
            frame.columns[position].column(),
            row_ctx,
            record,
            &frame.field_root,
        )
    });
    let row_title = titled.as_ref().map(PreparedColumn::text);
    // 主列没有取值时它的文字是占位符，各行都一样，读屏改念行主键。
    let row_name = match (&titled, row_title.as_deref()) {
        (Some(titled), Some(text)) if !titled.state().trim().is_empty() => text.trim(),
        _ => key,
    };

    let buf = &mut sink.buf;
    buf.push_static("<tr class=\"");
    buf.push_raw(ElementKind::TABLE_ROW.default_classes());
    buf.push_static("\"");
    if check == RowCheckState::Checked {
        buf.push_static(" aria-selected=\"true\"");
    }
    if frame.tree {
        buf.push_static(" aria-level=\"");
        buf.push_usize(depth + 1);
        buf.push_static("\" aria-posinset=\"");
        buf.push_usize(posinset as usize);
        buf.push_static("\" aria-setsize=\"");
        match setsize {
            Some(size) => buf.push_usize(size as usize),
            None => buf.push_static("-1"),
        }
        buf.push_static("\"");
        if record.has_children() {
            buf.push_static(if expanded {
                " aria-expanded=\"true\""
            } else {
                " aria-expanded=\"false\""
            });
        }
        buf.push_static(" data-depth=\"");
        buf.push_usize(depth);
        buf.push_static("\"");
    }
    if !frame.added.is_empty() && frame.added.contains(key) {
        buf.push_static(" data-livecell-added=\"\"");
    }
    buf.push_static(" data-livecell-key=\"row:");
    buf.push_attr_escaped(key);
    buf.push_static("\"");
    if frame.reorderable
        && let Some(index) = index
    {
        buf.push_static(" draggable=\"true\" data-livecell-reorder-index=\"");
        buf.push_usize(index);
        buf.push_static("\" data-livecell-reorder-key=\"");
        buf.push_attr_escaped(key);
        buf.push_static("\"");
    }
    buf.push_static(">");

    let mut lead = 0;
    if frame.reorderable {
        match index {
            Some(index) => reorder_cell(frame, lead, index, key, row_name, sink),
            None => {
                write_lead_td_open(frame, lead, ElementKind::TABLE_REORDER_HANDLE, sink.buf);
                sink.buf.push_static("</td>");
            }
        }
        lead += 1;
    }
    if frame.is_expandable() {
        expand_cell(frame, lead, record, row_name, sink);
        lead += 1;
    }
    // 整行可点，但链接只写在标题列上：键盘与读屏每行只有一个入口，其余列是正文色的纯文本；点其余格子由浏览器转给这个链接。
    let plain = RecordLink::default();
    if frame.table.rows.selectable {
        select_cell(frame, lead, record, check, row_name, sink);
    }
    for (position, column) in frame.columns.iter().enumerate() {
        let tree = (frame.tree && position == 0).then_some(depth);
        let link = if Some(position) == title {
            &link
        } else {
            &plain
        };
        let row_title = row_title.as_deref().filter(|_| Some(position) != title);
        cell(
            frame, position, *column, &row_ctx, record, link, tree, expanded, row_title, row_name,
            sink,
        );
    }
    if let Some(source) = &frame.table.rows.actions {
        let actions_name = format!("{}.{}", frame.field_root, key);
        let actions_ctx = row_ctx
            .for_field(&actions_name, row_ctx.state())
            .at_position(PositionDefault::TABLE_ROW);
        let attributes = frame
            .actions_sticky()
            .styled(AttrBag::new().class(ElementKind::TABLE_CELL.default_classes()));
        let mut wrapper = AttrBag::new().class(ElementKind::TABLE_ROW_ACTIONS.default_classes());
        // 有选中行时整组停用：`inert` 同时挡住鼠标与键盘，任意行内控件（含自定义的）都在内。
        if !frame.selected.is_empty() {
            wrapper = wrapper.boolean("inert", true).aria("disabled", "true");
        }
        let actions_body = Lazy::new(|inner: &mut RenderSink<'_>| {
            source.get(&actions_ctx).render(&actions_ctx, inner);
        });
        sink.render(crate::view! {
            <td ..&attributes>
                <div ..&wrapper>{&actions_body}</div>
            </td>
        });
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
    expanded: bool,
    row_title: Option<&str>,
    row_name: &str,
    sink: &mut RenderSink<'_>,
) {
    let chrome = column.column();
    let row_editable = frame.table.rows.is_cell_editable(&chrome.name, ctx);
    let mut prepared = PreparedColumn::new(chrome, *ctx, record, &frame.field_root)
        .with_row_title(row_title)
        .with_record_link(link)
        .with_title(frame.stack_title() == Some(position))
        .with_row_editable(row_editable)
        .with_selection_locked(!frame.selected.is_empty());
    if let Some(bindings) = frame.row_action_bindings() {
        prepared = prepared.with_row_action_bindings(bindings);
    }
    if chrome.url.is_none()
        && let Some(key) = chrome.filter_key.as_deref()
        && frame.state.capabilities().allows_filter(key)
    {
        let value = match &chrome.filter_value {
            Some(closure) => closure.get(ctx),
            None => prepared.state(),
        };
        if !value.is_empty() {
            prepared = prepared
                .with_filter_url(Some(frame.state.set_filters_url(&[(key, value.as_str())])));
        }
    }
    let meta = &frame.col_meta[position];
    if !meta.has_dynamic_attrs && !frame.table.view.stack_narrow {
        let buf = &mut sink.buf;
        buf.push_raw(&meta.td_open_prefix);
        if !meta.static_style_attr.is_empty() || tree.is_some() {
            buf.push_static(" style=\"");
            if !meta.static_style_attr.is_empty() {
                buf.push_raw(&meta.static_style_attr);
            }
            if let Some(depth) = tree {
                if !meta.static_style_attr.is_empty() {
                    buf.push_static(";");
                }
                buf.push_static("padding-inline-start:calc(var(--kxed-table-cell-x) + ");
                buf.push_usize(depth);
                buf.push_static(" * ");
                buf.push_raw(frame.tree_indent);
                buf.push_static(")");
            }
            buf.push_static("\"");
        }
        buf.push_static(">");
        if tree.is_some() {
            tree_toggle(frame, record, row_name, expanded, sink);
        }
        if let Some(text) = &chrome.description_above {
            write_description(&text.get(ctx), chrome.description_monospace, sink);
        }
        if chrome.tooltip.is_none()
            && chrome.limit.is_none()
            && chrome.words.is_none()
            && !chrome.truncate
        {
            column.cell(&prepared, sink);
        } else {
            prepared.wrap_cell_tooltip(
                Lazy(|inner: &mut crate::RenderSink<'_>| column.cell(&prepared, inner)),
                sink,
            );
        }
        if let Some(text) = &chrome.description_below {
            write_description(&text.get(ctx), chrome.description_monospace, sink);
        }
        sink.buf
            .push_static(if meta.row_header { "</th>" } else { "</td>" });
        return;
    }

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
            let html = sink.capture(|s| {
                prepared.wrap_cell_tooltip(
                    Lazy(|inner: &mut crate::RenderSink<'_>| column.cell(&prepared, inner)),
                    s,
                );
            });
            if html.is_empty() {
                // 没有内容的格子在卡片里不留列名，否则整张卡片多出一行只有标签的空白。
                attrs = attrs.data("stack-empty", "");
            }
            Some(html)
        }
    } else {
        None
    };
    let cell_body = Lazy::new(|s: &mut RenderSink<'_>| {
        if tree.is_some() {
            tree_toggle(frame, record, row_name, expanded, s);
        }
        if let Some(text) = &chrome.description_above {
            write_description(&text.get(ctx), chrome.description_monospace, s);
        }
        if let Some(html) = &buffered_content {
            s.buf.push_raw(html);
        } else {
            prepared.wrap_cell_tooltip(
                Lazy(|inner: &mut crate::RenderSink<'_>| column.cell(&prepared, inner)),
                s,
            );
        }
        if let Some(text) = &chrome.description_below {
            write_description(&text.get(ctx), chrome.description_monospace, s);
        }
    });
    if meta.row_header {
        let attrs = attrs.attr("scope", "row");
        sink.render(crate::view! {
            <th ..&attrs>{&cell_body}</th>
        });
    } else {
        sink.render(crate::view! {
            <td ..&attrs>{&cell_body}</td>
        });
    }
}

fn write_description(text: &str, monospace: bool, sink: &mut RenderSink<'_>) {
    if text.is_empty() {
        return;
    }
    let buf = &mut sink.buf;
    buf.push_static("<div class=\"");
    buf.push_raw(ElementKind::TABLE_DESCRIPTION.default_classes());
    buf.push_static(if monospace {
        "\" data-kxed-monospace>"
    } else {
        "\">"
    });
    buf.push_escaped(text);
    buf.push_static("</div>");
}
