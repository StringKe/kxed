//! 工具条：起始侧是全局搜索与筛选入口，末尾侧是产品动作、分组、密度与列设置。
//! 每页条数随分页条渲染。选中之后的批量动作在独立的 `ActionBar` 里；「已生效筛选」指示条与查询表单是工具条的兄弟节点，它们整行铺开。

mod columns;
mod controls;
mod filters;
mod settings;

use super::{hooks, Frame};
use crate::hooks::TableHook;
use crate::sdui::fields::select_panel::simple::SimpleSelect;
use crate::sdui::schema::{ElementKind, Size};
use crate::sdui::table::url::KEY_SEARCH;
use crate::sdui::{Html, HtmlDiv, HtmlInput, HtmlSpan, ToHtml};

pub(super) use controls::per_page_select;

pub(super) fn render(frame: &Frame<'_>) -> Option<Html> {
    let table = frame.table;
    let mut search_group = Vec::new();
    if let Some(start) = hooks::render(frame, TableHook::ToolbarStart) {
        search_group.push(start);
    }
    if table.toolbar.searchable {
        if let Some(before) = hooks::render(frame, TableHook::ToolbarSearchBefore) {
            search_group.push(before);
        }
        search_group.push(search(frame));
        if let Some(after) = hooks::render(frame, TableHook::ToolbarSearchAfter) {
            search_group.push(after);
        }
    }
    if let Some(panel) = filters::panel(frame) {
        search_group.push(panel);
    }
    let mut options = Vec::new();
    if let Some(source) = &table.toolbar.extra {
        options.push(source.get(&frame.ctx).render(&frame.ctx));
    }
    if let Some(control) = controls::group_select(frame) {
        options.push(control);
    }
    if let Some(control) = controls::density_select(frame) {
        options.push(control);
    }
    if let Some(panel) = settings::panel(frame) {
        options.push(panel);
    }
    if let Some(end) = hooks::render(frame, TableHook::ToolbarEnd) {
        options.push(end);
    }
    if search_group.is_empty() && options.is_empty() {
        return None;
    }
    let mut bar = HtmlDiv::new().class(ElementKind::TABLE_TOOLBAR.default_classes());
    if let Some(size) = table.toolbar.size.data_value() {
        bar = bar.data(Size::DATA, size);
    }
    if !search_group.is_empty() {
        bar = bar.child(group("kxed-table-toolbar-search", search_group));
    }
    if !options.is_empty() {
        bar = bar.child(group("kxed-table-toolbar-options", options));
    }
    Some(bar.to_html())
}

fn group(class: &str, children: Vec<Html>) -> Html {
    HtmlDiv::new().class(class).children(children).to_html()
}

pub(super) fn indicators(frame: &Frame<'_>) -> Option<Html> {
    filters::indicators(frame)
}

pub(super) fn query_wrap(frame: &Frame<'_>, wrap: HtmlDiv) -> HtmlDiv {
    filters::query_wrap(frame, wrap)
}

pub(super) fn query_form(frame: &Frame<'_>) -> Option<Html> {
    filters::query_form(frame)
}

/// 搜索框的值取自查询而不是 store：查询是从 URL 重建的那一份，让 store 决定显示什么会在重挂后显示一个并未生效的搜索词。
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
            frame.table.toolbar.search_debounce.as_millis().to_string(),
        )
        .to_html()
}

/// 工具条里的下拉都是「一个可见 label 加一个自定义下拉」。字段外壳会把控件档位重置为 md，所以工具条的档位要再写到外壳上。
pub(super) fn labelled_select(frame: &Frame<'_>, label: &str, control: Html) -> Html {
    let mut wrapper = HtmlDiv::new().class(ElementKind::FIELD.default_classes());
    if let Some(size) = frame.table.toolbar.size.data_value() {
        wrapper = wrapper.data(Size::DATA, size);
    }
    wrapper
        .child(
            HtmlSpan::new()
                .class(ElementKind::LABEL.default_classes())
                .child(Html::text(label)),
        )
        .child(control)
        .to_html()
}

/// 工具条下拉的通用配置：立即回传，不做静默，并按紧凑模式渲染避免撑宽工具条。
pub(super) fn wired_select(target: String, label: &str, selected: &str) -> SimpleSelect {
    SimpleSelect::new(label, selected).model(target).compact()
}
