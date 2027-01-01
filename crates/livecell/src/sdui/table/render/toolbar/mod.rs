//! 标题带：起始侧是标题或占标题位置的页签，末尾侧依次是全局搜索、产品动作、分组、密度与列设置；两者都没有时搜索靠起始侧。筛选与「已生效筛选」标签排在第二行；第一行只有末尾侧的操作时，筛选排在同一行的起始侧。
//! 列表页的标题带里有筛选行时，搜索框移到第二行开头。
//! 每页条数随分页条渲染。选中之后的批量动作在独立的 `ActionBar` 里；查询表单是标题带的兄弟节点，整行铺开。

mod columns;
mod controls;
mod filters;
mod settings;

use super::{Frame, hooks, tabs};
use crate::hooks::TableHook;
use crate::sdui::fields::select_panel::simple::SimpleSelect;
use crate::sdui::icons;
use crate::sdui::schema::{ElementKind, PositionDefault, Size};
use crate::sdui::table::filter::FiltersLayout;
use crate::sdui::table::url::KEY_SEARCH;
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, push_style, render_with_assets};

pub(super) use controls::per_page_select;

/// 一段已渲染的内容与它登记的资源。
type Part = (String, kxed_view::Assets);

/// 标题带，`with_filters` 为真时筛选也在这条带子里。
pub(super) fn render(frame: &Frame<'_>, with_filters: bool, sink: &mut RenderSink<'_>) {
    let table = frame.table;
    let search = render_with_assets(|s| {
        hooks::render(frame, TableHook::ToolbarStart, s);
        if table.toolbar.filters_layout == FiltersLayout::Query {
            filters::query_trigger(frame, s);
        } else if table.toolbar.searchable {
            hooks::render(frame, TableHook::ToolbarSearchBefore, s);
            search(frame, s);
            hooks::render(frame, TableHook::ToolbarSearchAfter, s);
        }
    });
    let options = render_with_assets(|s| {
        if let Some(slot) = &table.toolbar.extra {
            slot.render(&frame.ctx, s);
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
    let mut parts = Vec::with_capacity(4);
    if tabs::in_title_band(frame) {
        let strip = render_with_assets(|s| tabs::render(frame, s));
        parts.push(("kxed-table-toolbar-tabs", strip));
    }
    // 查询表单排布的搜索段只有窄屏的「筛选」键，留在第一行。
    let search_in_row = with_filters
        && table.toolbar.page_filters_above.is_some()
        && table.toolbar.filters_layout != FiltersLayout::Query;
    if search_in_row {
        let row = render_with_assets(|s| {
            let (html, assets) = &search;
            if !html.is_empty() {
                s.assets.extend_assets(assets);
                let html = crate::PreEscaped(html.as_str());
                s.render(crate::view! {
                    <div class="kxed-table-toolbar-search">{html}</div>
                });
            }
            filter_controls(frame, s);
        });
        parts.push(("kxed-table-toolbar-options", options));
        parts.push(("kxed-table-toolbar-filters", row));
    } else {
        parts.push(("kxed-table-toolbar-search", search));
        parts.push(("kxed-table-toolbar-options", options));
        if with_filters {
            parts.push(("kxed-table-toolbar-filters", filter_row(frame)));
        }
    }
    let heading = table
        .view
        .heading
        .as_deref()
        .map(|heading| (heading, table.view.heading_badge.as_deref()));
    // 起始侧空着时筛选行排到操作之前，两者同一行；焦点顺序跟着画面走。
    let first = parts.iter().find(|(_, (html, _))| !html.is_empty());
    if heading.is_none() && first.is_some_and(|(class, _)| *class == "kxed-table-toolbar-options") {
        parts.rotate_right(1);
    }
    bar(frame, heading, &parts, sink);
}

/// 筛选不在容器里时单独成一条工具条，排在上方部件之前。
pub(super) fn filter_bar(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let parts = [("kxed-table-toolbar-filters", filter_row(frame))];
    bar(frame, None, &parts, sink);
}

/// 筛选控件与「已生效筛选」标签同在一行，放不下时标签折到下一行。
fn filter_row(frame: &Frame<'_>) -> Part {
    render_with_assets(|s| filter_controls(frame, s))
}

fn filter_controls(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    filters::panel(frame, sink);
    hooks::render(frame, TableHook::FilterIndicatorsBefore, sink);
    filters::indicators(frame, sink);
    hooks::render(frame, TableHook::FilterIndicatorsAfter, sink);
}

fn bar(
    frame: &Frame<'_>,
    heading: Option<(&str, Option<&str>)>,
    parts: &[(&'static str, Part)],
    sink: &mut RenderSink<'_>,
) {
    let shown: Vec<(&str, crate::PreEscaped<&str>)> = parts
        .iter()
        .filter(|(_, (html, _))| !html.is_empty())
        .map(|(class, (html, _))| (*class, crate::PreEscaped(html.as_str())))
        .collect();
    if heading.is_none() && shown.is_empty() {
        return;
    }
    for (_, (_, assets)) in parts {
        sink.assets.extend_assets(assets);
    }
    if heading.is_some_and(|(_, badge)| badge.is_some()) {
        push_style(sink, crate::sdui::display::display_style());
    }
    let mut attrs = AttrBag::new().class(ElementKind::TABLE_TOOLBAR.default_classes());
    if let Some(size) = frame.table.toolbar.size.data_value() {
        attrs = attrs.data(Size::DATA, size);
    }
    let icon = frame
        .table
        .view
        .heading_icon
        .clone()
        .unwrap_or_else(icons::table);
    sink.render(crate::view! {
        <div ..&attrs>
            @if let Some((heading, badge)) = heading {
                <h2 class="kxed-table-heading">
                    <span class="kxed-table-heading-icon" aria-hidden="true">{&icon}</span>
                    {heading}
                    @if let Some(badge) = badge {
                        <span class="kxed-badge kxed-color-gray" data-variant="light">{badge}</span>
                    }
                </h2>
            }
            @for (class, html) in &shown key=*class {
                <div class={*class}>{html}</div>
            }
        </div>
    });
}

/// 标题带与白面板之间隔着筛选行或查询表单。
pub(super) fn has_filter_area(frame: &Frame<'_>) -> bool {
    filters::has_area(frame)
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
