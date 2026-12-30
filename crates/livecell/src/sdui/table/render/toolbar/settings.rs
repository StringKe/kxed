//! 列设置面板：显隐勾选与列顺序。勾选状态写进 `<表>_cols`，顺序写进 `<表>_order`，两者都是 URL 状态，分享链接、浏览器回退与换进程重挂之后按同一套列设置渲染。

use super::super::{Frame, toggled_on};
use crate::sdui::actions::{ActionIcon, Button};
use crate::sdui::schema::{Color, ElementKind, Size, Variant};
use crate::sdui::table::column::Column;
use crate::sdui::table::state::COLUMN_MOVE;
use crate::sdui::{
    AttrBag, AttrBagExt, MessageArg, PreEscaped, RenderSink, SchemaComponent, icons,
};
use serde_json::json;

/// 面板入口是 `<summary>`：保留 details 的开合与键盘语义，外观借 Button default 并随工具条取档（与工具条输入同高）。
pub(super) fn summary_attrs(size: Size) -> AttrBag {
    size.apply(
        AttrBag::new()
            .class(ElementKind::BUTTON.default_classes())
            .class(Color::Primary.class())
            .class(Variant::Default.class()),
    )
}

/// 作者没写开关时，这张表用不用得上列设置：存在默认隐藏的可切换列、开了列排序或列固定，或地址里已带列勾选（旧链接收起的列只能从面板找回来）。
fn useful(frame: &Frame<'_>, columns: &[&Column]) -> bool {
    let view = &frame.table.view;
    view.reorderable_columns
        || view.pinnable_columns
        || columns
            .iter()
            .any(|column| !column.always_visible && column.hidden_by_default)
        || frame.state.query().visible_columns().is_some()
}

/// 收起的列也要渲染出自己的勾选框：浏览器按 array 形状收集同一条 model 上全部勾中的 value，缺席的列会被当成「取消勾选」而永远回不来。
pub(super) fn panel(frame: &Frame<'_>, sink: &mut RenderSink<'_>) -> bool {
    let table = frame.table;
    if table.view.column_settings == Some(false) {
        return false;
    }
    let reorder = table.view.reorderable_columns;
    let pinnable = table.view.pinnable_columns;
    let columns = ordered(frame);
    if table.view.column_settings.is_none() && !useful(frame, &columns) {
        return false;
    }
    let visible = columns
        .iter()
        .filter(|column| toggled_on(table, column))
        .count();
    let last = columns.len().saturating_sub(1);
    let active_columns: Vec<(usize, &Column)> = columns
        .into_iter()
        .enumerate()
        .filter(|(_, column)| !column.always_visible || reorder || pinnable)
        .collect();
    if active_columns.is_empty() {
        return false;
    }
    let details_class = ElementKind::TABLE_COLUMN_TOGGLE.default_classes();
    let columns_label = table.toolbar.columns_label.get(&frame.ctx);
    let body_attrs = AttrBag::new()
        .data("livecell-field", frame.state.columns_path())
        .data("placement", "bottom-end");
    let shown = active_columns
        .iter()
        .filter(|(_, column)| toggled_on(table, column))
        .count();
    // 整张表只剩一列可见（始终可见的列也算）时锁住它的勾选框，表格至少保留一列。
    let last_visible = visible == 1;
    let head = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        head(frame, &active_columns, shown, s);
    });
    let rows = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        for &(position, column) in &active_columns {
            let label = column.header_label(&frame.ctx);
            let label_ref = label.as_str();
            let inner = crate::Lazy::new(|inner_sink: &mut RenderSink<'_>| {
                if column.always_visible {
                    inner_sink.render(crate::view! { <span>{label_ref}</span> });
                } else {
                    toggle_box(frame, label_ref, column, last_visible, inner_sink);
                }
                if reorder {
                    let moves = crate::Lazy::new(|s: &mut RenderSink<'_>| {
                        move_button(frame, column, -1, position > 0, s);
                        move_button(frame, column, 1, position < last, s);
                    });
                    inner_sink
                        .render(crate::view! { <div class="kxed-button-group">{&moves}</div> });
                }
                if pinnable {
                    super::columns::pin_controls(frame, column, inner_sink);
                }
            });
            s.render(crate::view! {
                <div class="kxed-table-column-setting">{&inner}</div>
            });
        }
    });
    let trigger_attrs = summary_attrs(table.toolbar.size)
        .class("kxed-table-columns-trigger")
        .aria("label", &columns_label);
    sink.render(crate::view! {
        <details class={details_class}>
            <summary ..&trigger_attrs>
                <span class={ElementKind::BUTTON_SECTION.default_classes()} aria-hidden="true">{icons::columns_3()}</span>
            </summary>
            <div ..&body_attrs>
                <div class="kxed-table-column-head">{&head}</div>
                <div class="kxed-table-column-list">{&rows}</div>
            </div>
        </details>
    });
    true
}

/// 列表上方的固定顶栏：「已显示 N / M 列」与「全选」「重置」。两个按钮各写一次完整的列集合，只产生一次状态变化；
/// 已经全选、或已经等于这张表声明的默认列时置灰；「重置」还恢复列宽，存有列宽时由浏览器放开。
fn head(frame: &Frame<'_>, columns: &[(usize, &Column)], shown: usize, sink: &mut RenderSink<'_>) {
    let toggleable: Vec<&Column> = columns
        .iter()
        .map(|(_, column)| *column)
        .filter(|column| !column.always_visible)
        .collect();
    let names = |keep: &dyn Fn(&Column) -> bool| -> Vec<&str> {
        toggleable
            .iter()
            .filter(|column| keep(column))
            .map(|column| column.name.as_str())
            .collect()
    };
    let current = names(&|column| toggled_on(frame.table, column));
    let all = names(&|_| true);
    let defaults = names(&|column| !column.hidden_by_default);
    // 文案里的数字要加粗：先用占位符取到整句，再在占位符处换成 <strong>。
    const MARK: &str = "\u{E000}";
    let count = frame.ctx.sdui_with(
        "sdui-table-columns-shown",
        &[
            ("shown", MessageArg::Text(MARK.to_owned())),
            ("total", MessageArg::Number(columns.len() as f64)),
        ],
    );
    let (before, after) = count.split_once(MARK).unwrap_or((count.as_str(), ""));
    sink.render(crate::view! {
        <span class="kxed-table-column-count">{before}<strong>{shown}</strong>{after}</span>
    });
    let buttons = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        let select_all = frame.ctx.sdui("sdui-table-columns-select-all");
        column_set_button(frame, &select_all, &all, current == all)
            .render_schema(&frame.ctx.without_position(), s);
        let reset = frame.ctx.sdui("sdui-table-columns-reset");
        // 已存列宽只有浏览器知道：table-grid 按这个标记放开按钮，点击时一并清掉列宽。
        column_set_button(frame, &reset, &defaults, current == defaults)
            .extra_attribute("data-kxed-columns-reset", "")
            .render_schema(&frame.ctx.without_position(), s);
    });
    sink.render(crate::view! {
        <div class="kxed-table-column-actions">{&buttons}</div>
    });
}

fn column_set_button(frame: &Frame<'_>, label: &str, names: &[&str], already: bool) -> Button {
    let button = Button::make(label.to_owned()).subtle().size(Size::Xs);
    if already {
        return button.disabled();
    }
    button
        .extra_attribute("data-livecell-update", frame.state.columns_target())
        .extra_attribute("data-livecell-update-value", json!(names).to_string())
        .extra_attribute("data-livecell-optimistic", "false")
}

/// 面板按用户排过的顺序列出全部在场的列，不做固定列的分区：面板排的是偏好顺序。
fn ordered<'a>(frame: &Frame<'a>) -> Vec<&'a Column> {
    let mut columns: Vec<&Column> = frame
        .table
        .columns
        .iter()
        .map(|column| column.column())
        .filter(|column| column.visible.get(&frame.ctx))
        .collect();
    if let Some(order) = frame.state.query().column_order() {
        let rank = |name: &str| {
            order
                .iter()
                .position(|item| item == name)
                .unwrap_or(order.len())
        };
        columns.sort_by_key(|column| rank(&column.name));
    }
    columns
}

fn toggle_box(
    frame: &Frame<'_>,
    label: &str,
    column: &Column,
    last_visible: bool,
    sink: &mut RenderSink<'_>,
) {
    let mut control = AttrBag::new().class(ElementKind::CHECKBOX.default_classes());
    if toggled_on(frame.table, column) {
        control = control.boolean("checked", true);
        // 禁用的勾选框仍按勾中收集进数组，勾别的列时这一列不会被当成取消。
        if last_visible {
            control = control.boolean("disabled", true);
        }
    }
    control = control
        .data("livecell-debounce", "0")
        .data("livecell-events", "change")
        .data("livecell-model", frame.state.columns_target())
        .data("livecell-value", "array")
        .attr("type", "checkbox")
        .attr("value", &column.name);
    let label_class = ElementKind::CHECKBOX_FIELD.default_classes();
    sink.render(crate::view! {
        <label class={label_class}>
            <input ..&control>
            <span>{label}</span>
        </label>
    });
}

/// 上下移只发意图，服务端相对应用时的顺序挪一格，同一次渲染上连点两次挪两格。
fn move_button(
    frame: &Frame<'_>,
    column: &Column,
    by: i64,
    enabled: bool,
    sink: &mut RenderSink<'_>,
) {
    let (earlier, later) = &frame.table.view.move_column_labels;
    let label = if by < 0 { earlier } else { later }.get(&frame.ctx);
    let icon = if by < 0 {
        icons::arrow_left()
    } else {
        icons::arrow_right()
    };
    let mut button = setting_icon(frame, column, &label, icon);
    if enabled {
        let intent = json!({ COLUMN_MOVE: column.name, "by": by });
        button = button
            .extra_attribute("data-livecell-update", frame.state.order_target())
            .extra_attribute("data-livecell-update-value", intent.to_string())
            .extra_attribute("data-livecell-optimistic", "false");
    } else {
        button = button.disabled();
    }
    button.render_schema(&frame.ctx.without_position(), sink);
}

/// 列设置里的动作键只有图标（subtle 灰色 ActionIcon，与条目的上移下移同一画法），窄屏下一行放得下；文字进可访问名。
pub(super) fn setting_icon(
    frame: &Frame<'_>,
    column: &Column,
    label: &str,
    icon: PreEscaped<String>,
) -> Button {
    ActionIcon::make(
        format!("{label}: {}", column.header_label(&frame.ctx)),
        icon,
    )
    .subtle()
    .color(Color::Gray)
}
