//! 行的前置控制列与交互辅助：树形展开按钮、行详情展开、拖拽重排、选择框与行点击链接。

use crate::sdui::i18n::MessageArg;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::table::column::RecordLink;
use crate::sdui::table::inline::inline_button_attrs;
use crate::sdui::table::records::Record;
use crate::sdui::table::render::Frame;
use crate::sdui::table::state::{RowCheckState, SET_TOGGLE};
use crate::sdui::{AttrBagExt, HtmlBuffer, Lazy, RenderSink};
use serde_json::{Value, json};

/// 展开格整格不算整行点击区，浏览器靠第二个类认它。
const EXPAND_CELL: ElementKind = ElementKind::new("kxed-table-cell kxed-table-expand-cell");

/// 行内按钮的可访问名：动作名接上这一行的叫法，读屏里各行的同一个按钮不重名。
fn control_name(frame: &Frame<'_>, action: &str, row_name: &str) -> String {
    frame.ctx.sdui_with(
        "sdui-table-row-control",
        &[
            ("action", MessageArg::Text(action.to_owned())),
            ("item", MessageArg::Text(row_name.to_owned())),
        ],
    )
}

/// 展开意图 `{"$toggle": key}` 发到给定的展开集合；服务端在应用时解析并写回数组。
fn toggle_button(
    frame: &Frame<'_>,
    target: &str,
    key: &str,
    row_name: &str,
    open: bool,
    sink: &mut RenderSink<'_>,
) {
    let action = if open {
        &frame.row_labels.collapse
    } else {
        &frame.row_labels.expand
    };
    let label = control_name(frame, action, row_name);
    let buf = &mut sink.buf;
    buf.push_static("<button class=\"");
    buf.push_raw(ElementKind::TABLE_TREE_TOGGLE.default_classes());
    buf.push_static("\" type=\"button\" aria-expanded=\"");
    buf.push_static(if open { "true" } else { "false" });
    buf.push_static("\" aria-label=\"");
    buf.push_attr_escaped(&label);
    buf.push_static("\" data-livecell-update=\"");
    buf.push_attr_escaped(target);
    buf.push_static("\"");
    write_toggle_json_attr(buf, key);
    buf.push_static(" data-livecell-optimistic=\"false\"></button>");
}

pub(super) fn tree_toggle(
    frame: &Frame<'_>,
    record: &Record,
    row_name: &str,
    open: bool,
    sink: &mut RenderSink<'_>,
) {
    if !record.has_children() {
        sink.buf
            .push_static("<span class=\"kxed-table-tree-toggle\" aria-hidden=\"true\"></span>");
        return;
    }
    toggle_button(
        frame,
        &frame.expanded_target,
        record.key(),
        row_name,
        open,
        sink,
    );
}

pub(super) fn expand_cell(
    frame: &Frame<'_>,
    lead: u32,
    record: &Record,
    row_name: &str,
    sink: &mut RenderSink<'_>,
) {
    let open = frame.state.is_detail_open(record.key());
    write_lead_td_open(frame, lead, EXPAND_CELL, sink.buf);
    toggle_button(
        frame,
        &frame.details_target,
        record.key(),
        row_name,
        open,
        sink,
    );
    sink.buf.push_static("</td>");
}

/// 整行点击行为：URL 优先于动作，能写成地址的行为要保持可分享、可回退。
pub(super) fn record_link(frame: &Frame<'_>, ctx: &ClosureCtx<'_>, record: &Record) -> RecordLink {
    let rows = &frame.table.rows;
    if let Some(url) = &rows.record_url {
        let url = url.get(ctx);
        if !url.is_empty() {
            let skeleton = match &rows.record_skeleton_by {
                Some(by) => by.get(ctx),
                None => rows.record_skeleton.clone(),
            };
            return RecordLink::url(&url, rows.record_url_new_tab)
                .with_skeleton(skeleton)
                .for_row();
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
    RecordLink::action(action, &params).for_row()
}

/// 落点由 runtime 的 `data-livecell-reorder` 在 drop 时读出，以与上下移按钮相同的 `[起点, 落点, key]` 调用重排动作；服务端按 key 在应用时的这一页里找行。
pub(super) fn write_lead_td_open(
    frame: &Frame<'_>,
    lead: u32,
    kind: ElementKind,
    buf: &mut HtmlBuffer,
) {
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
    if key.bytes().all(|b| {
        (0x20..0x7f).contains(&b) && !matches!(b, b'"' | b'\\' | b'&' | b'<' | b'>' | b'\'')
    }) {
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
pub(super) fn reorder_cell(
    frame: &Frame<'_>,
    lead: u32,
    index: usize,
    key: &str,
    row_name: &str,
    sink: &mut RenderSink<'_>,
) {
    let last = frame.state.records().len().saturating_sub(1);
    let up = &frame.row_labels.move_up;
    let down = &frame.row_labels.move_down;
    let moves = |to: usize| (to, json!([index, to, key]));
    let attrs = frame.lead(lead, ElementKind::TABLE_REORDER_HANDLE);
    let body = Lazy::new(|s: &mut RenderSink<'_>| {
        let previous = (index > 0).then(|| moves(index - 1));
        let next = (index < last).then(|| moves(index + 1));
        step(frame, up, row_name, previous, s);
        step(frame, down, row_name, next, s);
    });
    sink.render(crate::view! {
        <td ..&attrs>{&body}</td>
    });
}

fn step(
    frame: &Frame<'_>,
    label: &str,
    row_name: &str,
    target: Option<(usize, Value)>,
    sink: &mut RenderSink<'_>,
) {
    let attrs = inline_button_attrs().aria("label", control_name(frame, label, row_name));
    let attrs = if let Some((to, params)) = target {
        attrs
            .data("livecell-click", frame.state.reorder_action())
            .data("livecell-params", params.to_string())
            // 点下后由 kxed:reorder 念出新位置，与拖放一样按本页内的次序数。
            .data("livecell-moved", (to + 1).to_string())
    } else {
        attrs.boolean("disabled", true)
    };
    sink.render(crate::view! {
        <button ..&attrs>{label}</button>
    });
}

/// 普通表格的选择框按 array 形状回传：浏览器在 `data-livecell-field` 范围内收集同一条 model 上全部勾中的 value。树形表格改发切换意图，父子联动由服务端按应用时的树计算，半选渲染成 indeterminate。
pub(super) fn select_cell(
    frame: &Frame<'_>,
    lead: u32,
    record: &Record,
    check: RowCheckState,
    row_name: &str,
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
    buf.push_static(" aria-label=\"");
    buf.push_attr_escaped(&frame.row_labels.select_row);
    if !row_name.is_empty() {
        buf.push_static(" ");
        buf.push_attr_escaped(row_name);
    }
    buf.push_static("\"");
    if frame.tree {
        write_toggle_json_attr(buf, key);
    }
    buf.push_static(" type=\"checkbox\" value=\"");
    buf.push_attr_escaped(key);
    buf.push_static("\"></td>");
}
