//! 工具条：全局搜索、列设置、筛选面板、分组、每页条数与密度，以及选中之后出现的批量动作。
//! 「已生效筛选」指示条是工具条的兄弟节点，它整行铺开，塞进工具条会挤掉控件。

mod controls;
mod filters;
mod settings;

use super::Frame;
use crate::schema::ElementKind;
use crate::table::url::KEY_SEARCH;
use crate::{Html, HtmlDiv, HtmlInput, HtmlLabel, HtmlSelect, HtmlSpan, ToHtml};

pub(super) fn render(frame: &Frame<'_>) -> Option<Html> {
    let table = frame.table;
    let mut children = Vec::new();
    if table.toolbar.searchable {
        children.push(search(frame));
    }
    if let Some(panel) = filters::panel(frame) {
        children.push(panel);
    }
    if let Some(panel) = settings::panel(frame) {
        children.push(panel);
    }
    if let Some(control) = controls::group_select(frame) {
        children.push(control);
    }
    if let Some(control) = controls::per_page_select(frame) {
        children.push(control);
    }
    if let Some(control) = controls::density_select(frame) {
        children.push(control);
    }
    if let Some(source) = &table.toolbar.extra {
        children.push(source.get(&frame.ctx).render(&frame.ctx));
    }
    if let (Some(source), false) = (&table.rows.bulk_actions, frame.selected.is_empty()) {
        children.push(controls::bulk_actions(frame, source));
    }
    if children.is_empty() {
        return None;
    }
    Some(
        HtmlDiv::new()
            .class(ElementKind::TABLE_TOOLBAR.default_classes())
            .children(children)
            .to_html(),
    )
}

pub(super) fn indicators(frame: &Frame<'_>) -> Option<Html> {
    filters::indicators(frame)
}

/// 搜索框的值取自查询而不是 store：查询是从 URL 重建的那一份，
/// 让 store 决定显示什么会在重挂后显示一个并未生效的搜索词。
fn search(frame: &Frame<'_>) -> Html {
    let placeholder = frame.table.toolbar.search_placeholder.get(&frame.ctx);
    HtmlInput::new()
        .class(ElementKind::TABLE_SEARCH.default_classes())
        .r#type("search")
        .value(frame.state.query().search())
        .placeholder(&placeholder)
        .aria("label", &placeholder)
        .data("livecell-model", frame.state.field_target(KEY_SEARCH))
        .data("livecell-events", "input")
        .data(
            "livecell-debounce",
            frame.table.toolbar.search_debounce.to_string(),
        )
        .to_html()
}

/// 工具条里的下拉都是「一个可见 label 加一个 select」，label 用 `<label>` 包住控件，
/// 点文字也能聚焦到控件上。
pub(super) fn labelled_select(label: &str, control: HtmlSelect) -> Html {
    HtmlLabel::new()
        .class(ElementKind::FIELD.default_classes())
        .child(
            HtmlSpan::new()
                .class(ElementKind::LABEL.default_classes())
                .child(Html::text(label)),
        )
        .child(control)
        .to_html()
}

/// 工具条下拉的通用属性：立即回传，不做静默。
pub(super) fn wired_select(target: String, label: &str) -> HtmlSelect {
    HtmlSelect::new()
        .class(ElementKind::INPUT.default_classes())
        .class(ElementKind::SELECT.default_classes())
        .aria("label", label)
        .data("livecell-model", target)
        .data("livecell-events", "change")
        .data("livecell-debounce", "0")
}
