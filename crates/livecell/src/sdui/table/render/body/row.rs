//! 一行的渲染：拖拽把手、展开按钮、行选择、单元格与行动作。树形子行的 `index` 为 None：
//! 拖拽重排只作用于根行，子行的把手列留空。

use super::Frame;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::table::column::{css_length, PreparedColumn, RecordLink, TableColumn};
use crate::sdui::table::inline::inline_button_attrs;
use crate::sdui::table::records::Record;
use crate::sdui::table::state::{RowCheckState, SET_TOGGLE};
use crate::sdui::{
    render_with_assets, AttrBag, AttrBagExt, HtmlBuffer, Lazy, RenderSink,
};
use serde_json::{json, Value};

pub(super) fn render(
    frame: &Frame<'_>,
    record: &Record,
    index: Option<usize>,
    depth: usize,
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
    let link = if frame.table.rows.record_url.is_some() || frame.table.rows.record_action.is_some() {
        record_link(frame, &row_ctx, record)
    } else {
        RecordLink::default()
    };

    let buf = &mut sink.buf;
    buf.push_static("<tr class=\"");
    buf.push_raw(ElementKind::TABLE_ROW.default_classes());
    buf.push_static("\"");
    if check == RowCheckState::Checked {
        buf.push_static(" aria-selected=\"true\"");
    }
    if frame.tree {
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
    if frame.reorderable {
        if let Some(index) = index {
            buf.push_static(" draggable=\"true\" data-livecell-reorder-index=\"");
            buf.push_usize(index);
            buf.push_static("\" data-livecell-reorder-key=\"");
            buf.push_attr_escaped(key);
            buf.push_static("\"");
        }
    }
    buf.push_static(">");

    let mut lead = 0;
    if frame.reorderable {
        match index {
            Some(index) => reorder_cell(frame, lead, index, key, sink),
            None => {
                write_lead_td_open(frame, lead, ElementKind::TABLE_REORDER_HANDLE, sink.buf);
                sink.buf.push_static("</td>");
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
        cell(
            frame, position, *column, &row_ctx, record, link, tree, expanded, sink,
        );
    }
    if let Some(source) = &frame.table.rows.actions {
        let actions_name = format!("{}.{}", frame.field_root, key);
        let actions_ctx = row_ctx.for_field(&actions_name, row_ctx.state());
        let attributes = frame
            .actions_sticky()
            .styled(AttrBag::new().class(ElementKind::TABLE_CELL.default_classes()));
        let actions_class = ElementKind::TABLE_ROW_ACTIONS.default_classes();
        let actions_body = Lazy::new(|inner: &mut RenderSink<'_>| {
            source.get(&actions_ctx).render(&actions_ctx, inner);
        });
        sink.render(crate::view! {
            <td ..&attributes>
                <div class={actions_class}>{&actions_body}</div>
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
    sink: &mut RenderSink<'_>,
) {
    let chrome = column.column();
    let prepared =
        PreparedColumn::new(chrome, *ctx, record, &frame.field_root).with_record_link(link);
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
            tree_toggle(frame, record, expanded, sink);
        }
        if let Some(text) = &chrome.description_above {
            write_description(&text.get(ctx), sink);
        }
        if chrome.tooltip.is_none() && chrome.limit.is_none() && chrome.words.is_none() {
            column.cell(&prepared, sink);
        } else {
            prepared.wrap_cell_tooltip(
                Lazy(|inner: &mut crate::RenderSink<'_>| column.cell(&prepared, inner)),
                sink,
            );
        }
        if let Some(text) = &chrome.description_below {
            write_description(&text.get(ctx), sink);
        }
        sink.buf.push_static("</td>");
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
            let (html, assets) = render_with_assets(|s| {
                prepared.wrap_cell_tooltip(
                    Lazy(|inner: &mut crate::RenderSink<'_>| column.cell(&prepared, inner)),
                    s,
                );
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
    let cell_body = Lazy::new(|s: &mut RenderSink<'_>| {
        if tree.is_some() {
            tree_toggle(frame, record, expanded, s);
        }
        if let Some(text) = &chrome.description_above {
            write_description(&text.get(ctx), s);
        }
        if let Some((html, assets)) = &buffered_content {
            s.assets.extend_assets(assets);
            s.buf.push_raw(html);
        } else {
            prepared.wrap_cell_tooltip(
                Lazy(|inner: &mut crate::RenderSink<'_>| column.cell(&prepared, inner)),
                s,
            );
        }
        if let Some(text) = &chrome.description_below {
            write_description(&text.get(ctx), s);
        }
    });
    sink.render(crate::view! {
        <td ..&attrs>{&cell_body}</td>
    });
}

fn write_description(text: &str, sink: &mut RenderSink<'_>) {
    if text.is_empty() {
        return;
    }
    let buf = &mut sink.buf;
    buf.push_static("<div class=\"");
    buf.push_raw(ElementKind::TABLE_DESCRIPTION.default_classes());
    buf.push_static("\">");
    buf.push_escaped(text);
    buf.push_static("</div>");
}

/// 展开意图 `{"$toggle": key}` 发到给定的展开集合；服务端在应用时解析并写回数组。
fn toggle_button(
    frame: &Frame<'_>,
    target: &str,
    key: &str,
    open: bool,
    sink: &mut RenderSink<'_>,
) {
    let label = if open {
        &frame.row_labels.collapse
    } else {
        &frame.row_labels.expand
    };
    let buf = &mut sink.buf;
    buf.push_static("<button class=\"");
    buf.push_raw(ElementKind::TABLE_TREE_TOGGLE.default_classes());
    buf.push_static("\" type=\"button\" aria-expanded=\"");
    buf.push_static(if open { "true" } else { "false" });
    buf.push_static("\" aria-label=\"");
    buf.push_attr_escaped(label);
    buf.push_static("\" data-livecell-update=\"");
    buf.push_attr_escaped(target);
    buf.push_static("\"");
    write_toggle_json_attr(buf, key);
    buf.push_static(" data-livecell-optimistic=\"false\"></button>");
}

fn tree_toggle(frame: &Frame<'_>, record: &Record, open: bool, sink: &mut RenderSink<'_>) {
    let buf = &mut sink.buf;
    if !record.has_children() {
        buf.push_static("<span class=\"kxed-table-tree-toggle\" aria-hidden=\"true\"></span>");
        return;
    }
    buf.push_raw(if open {
        &frame.row_templates.tree_toggle_open
    } else {
        &frame.row_templates.tree_toggle_closed
    });
    write_toggle_json_attr(buf, record.key());
    buf.push_static(" data-livecell-optimistic=\"false\"></button>");
}

fn expand_cell(frame: &Frame<'_>, lead: u32, record: &Record, sink: &mut RenderSink<'_>) {
    let open = frame.state.is_detail_open(record.key());
    write_lead_td_open(frame, lead, ElementKind::TABLE_CELL, sink.buf);
    toggle_button(frame, &frame.details_target, record.key(), open, sink);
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
fn write_lead_td_open(frame: &Frame<'_>, lead: u32, kind: ElementKind, buf: &mut HtmlBuffer) {
    buf.push_static("<td class=\"");
    buf.push_raw(kind.default_classes());
    if !frame.has_fixed_start() {
        buf.push_static("\">");
        return;
    }
    buf.push_static(" kxed-table-lead kxed-table-fixed-start\" data-pin=\"start\" style=\"inset-inline-start:var(--kxed-pin-offset, calc(var(--kxed-table-lead) * ");
    buf.push_usize(lead as usize);
    buf.push_static("))\">");
}

fn write_toggle_json_attr(buf: &mut HtmlBuffer, key: &str) {
    if key
        .bytes()
        .all(|b| (0x20..0x7f).contains(&b) && !matches!(b, b'"' | b'\\' | b'&' | b'<' | b'>' | b'\''))
    {
        buf.push_static(" data-livecell-update-value=\"{&quot;$toggle&quot;:&quot;");
        buf.push_raw(key);
        buf.push_static("&quot;}\"");
        return;
    }
    buf.push_static(" data-livecell-update-value=\"");
    let encoded = serde_json::to_string(&json!({ SET_TOGGLE: key })).unwrap_or_default();
    buf.push_attr_escaped(&encoded);
    buf.push_static("\"");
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
    let attrs = frame.lead(lead, ElementKind::TABLE_REORDER_HANDLE);
    let body = Lazy::new(|s: &mut RenderSink<'_>| {
        step(frame, up, moves(index.saturating_sub(1)), index > 0, s);
        step(
            frame,
            down,
            moves(index.saturating_add(1)),
            index < last,
            s,
        );
    });
    sink.render(crate::view! {
        <td ..&attrs>{&body}</td>
    });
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
    sink.render(crate::view! {
        <button ..&attrs>{label}</button>
    });
}

/// 普通表格的选择框按 array 形状回传：浏览器在 `data-livecell-field` 范围内收集同一条 model 上全部勾中的 value。树形表格改发切换意图，父子联动由服务端按应用时的树计算，半选渲染成 indeterminate。
fn select_cell(
    frame: &Frame<'_>,
    lead: u32,
    record: &Record,
    check: RowCheckState,
    sink: &mut RenderSink<'_>,
) {
    let key = record.key();
    let buf = &mut sink.buf;
    write_lead_td_open(frame, lead, ElementKind::TABLE_CELL, buf);
    let prefix = match check {
        RowCheckState::Checked => &frame.row_templates.select_checked,
        RowCheckState::Mixed if frame.tree => &frame.row_templates.select_mixed,
        _ => &frame.row_templates.select_unchecked,
    };
    buf.push_raw(prefix);
    if frame.tree {
        write_toggle_json_attr(buf, key);
    }
    buf.push_static(" type=\"checkbox\" value=\"");
    buf.push_attr_escaped(key);
    buf.push_static("\"></td>");
}
