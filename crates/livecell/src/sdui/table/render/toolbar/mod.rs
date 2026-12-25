//! 工具条：起始侧是全局搜索与筛选入口，末尾侧是产品动作、分组、密度与列设置。
//! 每页条数随分页条渲染。选中之后的批量动作在独立的 `ActionBar` 里；「已生效筛选」指示条与查询表单是工具条的兄弟节点，它们整行铺开。

mod columns;
mod controls;
mod filters;
mod settings;

use super::{Frame, hooks};
use crate::hooks::TableHook;
use crate::sdui::fields::select_panel::simple::SimpleSelect;
use crate::sdui::schema::{ElementKind, PositionDefault, Size};
use crate::sdui::table::filter::FiltersLayout;
use crate::sdui::table::url::KEY_SEARCH;
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, render_with_assets};

pub(super) use controls::per_page_select;

pub(super) fn render(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let table = frame.table;
    let mut bar_filter = false;
    let (search_html, search_assets) = render_with_assets(|s| {
        hooks::render(frame, TableHook::ToolbarStart, s);
        if table.toolbar.searchable && table.toolbar.filters_layout != FiltersLayout::Query {
            hooks::render(frame, TableHook::ToolbarSearchBefore, s);
            search(frame, s);
            hooks::render(frame, TableHook::ToolbarSearchAfter, s);
        }
        bar_filter = filters::panel(frame, s) && table.toolbar.filters_layout == FiltersLayout::Bar;
    });
    let (options_html, options_assets) = render_with_assets(|s| {
        if let Some(source) = &table.toolbar.extra {
            source.get(&frame.ctx).render(&frame.ctx, s);
        }
        if let Some(source) = &table.toolbar.actions {
            let ctx = frame.ctx.at_position(PositionDefault::TABLE_TOOLBAR);
            source.get(&ctx).render(&ctx, s);
        }
        controls::refresh_button(frame, s);
        controls::group_select(frame, s);
        controls::density_select(frame, s);
        settings::panel(frame, s);
        hooks::render(frame, TableHook::ToolbarEnd, s);
    });
    if search_html.is_empty() && options_html.is_empty() {
        return;
    }
    sink.assets.extend_assets(&search_assets);
    sink.assets.extend_assets(&options_assets);
    let mut bar_attrs = AttrBag::new().class(ElementKind::TABLE_TOOLBAR.default_classes());
    if let Some(size) = table.toolbar.size.data_value() {
        bar_attrs = bar_attrs.data(Size::DATA, size);
    }
    // 顶部筛选栏放不进一行时由浏览器量宽度，把筛选栏挪到右侧按钮之后另起一行。
    if bar_filter {
        bar_attrs = bar_attrs.attr("x-data", "kxedToolbarWrap()");
    }
    let search_raw = (!search_html.is_empty()).then_some(crate::PreEscaped(search_html.as_str()));
    let options_raw =
        (!options_html.is_empty()).then_some(crate::PreEscaped(options_html.as_str()));
    sink.render(crate::view! {
        <div ..&bar_attrs>
            @if let Some(html) = search_raw {
                <div class="kxed-table-toolbar-search">{html}</div>
            }
            @if let Some(html) = options_raw {
                <div class="kxed-table-toolbar-options">{html}</div>
            }
        </div>
    });
}

pub(super) fn indicators(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    filters::indicators(frame, sink);
}

pub(super) fn query_wrap_attrs(frame: &Frame<'_>, wrap: AttrBag) -> AttrBag {
    filters::query_wrap_attrs(frame, wrap)
}

pub(super) fn write_query_wrap_state(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    filters::write_query_wrap_state(frame, sink);
}

pub(super) fn query_form(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    filters::query_form(frame, sink);
}

/// 搜索框的值取自查询而不是 store：查询是从 URL 重建的那一份，让 store 决定显示什么会在重挂后显示一个并未生效的搜索词。
fn search(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let placeholder = frame.table.toolbar.search_placeholder.get(&frame.ctx);
    let attrs = AttrBag::new()
        .class(ElementKind::TABLE_SEARCH.default_classes())
        .attr("type", "search")
        .attr("value", frame.state.query().search())
        .attr("placeholder", &placeholder)
        .aria("label", &placeholder)
        .data("livecell-model", frame.state.field_target(KEY_SEARCH))
        .data("livecell-events", "input")
        .data(
            "livecell-debounce",
            frame.table.toolbar.search_debounce.as_millis().to_string(),
        );
    sink.render(crate::view! {
        <span class="kxed-table-search-wrap">
            <span class="kxed-table-search-icon" aria-hidden="true">{crate::sdui::icons::search()}</span>
            <input ..&attrs>
        </span>
    });
}

/// 工具条里的下拉都是「一个可见 label 加一个自定义下拉」。字段外壳会把控件档位重置为 md，所以工具条的档位要再写到外壳上。
pub(super) fn labelled_select(
    frame: &Frame<'_>,
    label: &str,
    control: impl FnOnce(&mut RenderSink<'_>),
    sink: &mut RenderSink<'_>,
) {
    let mut attrs = AttrBag::new().class(ElementKind::FIELD.default_classes());
    if let Some(size) = frame.table.toolbar.size.data_value() {
        attrs = attrs.data(Size::DATA, size);
    }
    let label_class = ElementKind::LABEL.default_classes();
    let control = std::cell::Cell::new(Some(control));
    let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        if let Some(render) = control.take() {
            render(s);
        }
    });
    sink.render(crate::view! {
        <div ..&attrs>
            <span class={label_class}>{label}</span>
            {&body}
        </div>
    });
}

/// 工具条下拉的通用配置：立即回传，不做静默，并按紧凑模式渲染避免撑宽工具条。
pub(super) fn wired_select(target: String, label: &str, selected: &str) -> SimpleSelect {
    SimpleSelect::new(label, selected).model(target).compact()
}
