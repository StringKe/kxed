//! 工具条上的三个下拉与一组批量动作：列显隐、分组、每页条数。

use super::super::{toggled_on, Frame};
use super::{labelled_select, wired_select};
use crate::schema::{ElementKind, SchemaSource};
use crate::table::url::KEY_PER_PAGE;
use crate::{
    Html, HtmlDetails, HtmlDiv, HtmlInput, HtmlLabel, HtmlOption, HtmlSpan, HtmlSummary, ToHtml,
};
use serde_json::json;

/// 列显隐面板。收起的列也要渲染出自己的勾选框：浏览器按 array 形状收集同一条 model 上
/// 全部勾中的 value，缺席的列会被当成「取消勾选」而永远回不来。
pub(super) fn column_toggle(frame: &Frame<'_>) -> Option<Html> {
    let table = frame.table;
    let mut boxes = Vec::new();
    for column in &table.columns {
        let chrome = column.column();
        if !chrome.toggleable || !chrome.visible.get(&frame.ctx) {
            continue;
        }
        boxes.push(toggle_box(frame, chrome.header_label(&frame.ctx), chrome));
    }
    if boxes.is_empty() {
        return None;
    }
    Some(
        HtmlDetails::new()
            .class(ElementKind::TABLE_COLUMN_TOGGLE.default_classes())
            .child(
                HtmlSummary::new().child(Html::text(&table.toolbar.columns_label.get(&frame.ctx))),
            )
            .child(
                HtmlDiv::new()
                    .data("livewire-field", frame.state.columns_path())
                    .children(boxes),
            )
            .to_html(),
    )
}

fn toggle_box(frame: &Frame<'_>, label: String, column: &crate::table::Column) -> Html {
    let mut control = HtmlInput::new()
        .class(ElementKind::CHECKBOX.default_classes())
        .r#type("checkbox")
        .value(&column.name)
        .data("livewire-model", frame.state.columns_target())
        .data("livewire-value", "array")
        .data("livewire-events", "change")
        .data("livewire-debounce", "0");
    if toggled_on(frame.table, column) {
        control = control.checked();
    }
    HtmlLabel::new()
        .class(ElementKind::CHECKBOX_FIELD.default_classes())
        .child(control)
        .child(HtmlSpan::new().child(Html::text(&label)))
        .to_html()
}

pub(super) fn group_select(frame: &Frame<'_>) -> Option<Html> {
    let groups = &frame.table.toolbar.groups;
    if groups.is_empty() {
        return None;
    }
    let current = frame.state.query().group().map(|group| group.column());
    let label = frame.table.toolbar.group_label.get(&frame.ctx);
    let mut control = wired_select(frame.state.group_target(), &label).child(
        HtmlOption::new()
            .value("")
            .child(Html::text(
                &frame.table.toolbar.group_none_label.get(&frame.ctx),
            ))
            .to_html(),
    );
    for (column, text) in groups {
        let mut option = HtmlOption::new().value(column);
        if current == Some(column.as_str()) {
            option = option.selected();
        }
        control = control.child(option.child(Html::text(&text.get(&frame.ctx))));
    }
    Some(labelled_select(&label, control))
}

pub(super) fn per_page_select(frame: &Frame<'_>) -> Option<Html> {
    let options = &frame.table.toolbar.per_page_options;
    if options.is_empty() {
        return None;
    }
    let current = frame.state.query().per_page();
    let label = frame.table.toolbar.per_page_label.get(&frame.ctx);
    let mut control = wired_select(frame.state.field_target(KEY_PER_PAGE), &label);
    for option in options {
        let text = option.to_string();
        let mut element = HtmlOption::new().value(&text);
        if *option == current {
            element = element.selected();
        }
        control = control.child(element.child(Html::text(&text)));
    }
    Some(labelled_select(&label, control))
}

/// 批量动作的求值根是一条合成记录 `{"selected": [...], "count": n}`，
/// 按钮因此能用普通闭包把当前选中的 key 写进自己的参数。
pub(super) fn bulk_actions(frame: &Frame<'_>, source: &SchemaSource) -> Html {
    let selection = json!({"selected": frame.selected, "count": frame.selected.len()});
    let ctx = frame.ctx.for_record(&selection);
    HtmlDiv::new()
        .class(ElementKind::TABLE_ROW_ACTIONS.default_classes())
        .child(source.get(&ctx).render(&ctx))
        .to_html()
}
