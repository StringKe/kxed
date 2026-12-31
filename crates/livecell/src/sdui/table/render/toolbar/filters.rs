//! 筛选区。筛选栏、浮层筛选标签与折叠面板同「已生效筛选」标签排在一行；查询表单自己铺成一块白面板，入口按钮只在窄屏出现。
//! 清除走 `data-livecell-navigate` 链接而不是按钮：筛选是可分享、可回退、可粘贴的 URL 状态，清掉一维应当同样能被浏览器回退带回来。

use super::super::Frame;
use super::settings::summary_attrs;
use crate::sdui::schema::ElementKind;
use crate::sdui::table::filter::{
    FilterArea, FiltersLayout, PreparedFilter, QuerySearchMeta, query_scope_attrs, render_bar,
    render_chips, render_light, render_query, render_query_trigger, write_query_scope_state,
};
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, escape_text_into, render_with_assets};

fn area<'a>(frame: &Frame<'a>) -> FilterArea<'a> {
    let table: &'a crate::sdui::table::Table = frame.table;
    let toolbar = &table.toolbar;
    let search =
        (toolbar.searchable && toolbar.filters_layout == FiltersLayout::Query).then(|| {
            QuerySearchMeta {
                label: toolbar.search_label.get(&frame.ctx),
                placeholder: toolbar.search_placeholder.get(&frame.ctx),
            }
        });
    FilterArea {
        state: frame.state,
        ctx: frame.ctx,
        filters: &toolbar.filters,
        advanced_search: toolbar.advanced_search.as_ref(),
        texts: &toolbar.filter_texts,
        visible: toolbar.visible_filter_count,
        columns: toolbar.bar_columns,
        active_chips: toolbar.active_chips,
        search,
        trigger: false,
        refresh: refresh_in_form(frame).then(|| toolbar.refresh_label.get(&frame.ctx)),
    }
}

/// 查询表单排布下刷新键进表单操作行；表单没有任何控件时不渲染，刷新键仍留在工具条。
pub(super) fn refresh_in_form(frame: &Frame<'_>) -> bool {
    frame.table.toolbar.refreshable
        && layout(frame) == FiltersLayout::Query
        && has_query_controls(frame)
}

fn layout(frame: &Frame<'_>) -> FiltersLayout {
    frame.table.toolbar.filters_layout
}

/// 按声明判断，不看此刻有没有生效的筛选：页签放在哪里不能随筛选变化。
pub(super) fn has_area(frame: &Frame<'_>) -> bool {
    let toolbar = &frame.table.toolbar;
    !toolbar.filters.is_empty()
        || toolbar
            .advanced_search
            .as_ref()
            .is_some_and(|search| !search.is_empty())
        || (layout(frame) == FiltersLayout::Query && toolbar.searchable)
}

fn has_query_controls(frame: &Frame<'_>) -> bool {
    has_area(frame) || frame.table.toolbar.searchable
}

/// 查询表单在窄屏的抽屉开合作用域属性，写在表格外壳上，工具条里的「筛选」按钮与表单同在其中。
pub(super) fn query_wrap_attrs(frame: &Frame<'_>, wrap: AttrBag) -> AttrBag {
    if layout(frame) == FiltersLayout::Query && has_query_controls(frame) {
        return query_scope_attrs(&area(frame), wrap);
    }
    wrap
}

/// 查询表单作用域的隐藏状态输入，写在表格外壳内部起始位置。
pub(super) fn write_query_wrap_state(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    if layout(frame) == FiltersLayout::Query && has_query_controls(frame) {
        write_query_scope_state(&area(frame), sink);
    }
}

/// 查询表单，只在 `FiltersLayout::Query` 下出现，排在标题带与表格之间。
pub(super) fn query_form(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    match layout(frame) {
        FiltersLayout::Query => {
            render_query(&area(frame), sink);
        }
        FiltersLayout::Panel | FiltersLayout::Light | FiltersLayout::Bar => {}
    }
}

/// 筛选行里的控件：折叠面板、一行浮层筛选标签或顶部筛选栏。
pub(super) fn panel(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    match layout(frame) {
        FiltersLayout::Panel => details(frame, sink),
        FiltersLayout::Light => {
            render_light(&area(frame), sink);
        }
        FiltersLayout::Bar => {
            render_bar(&area(frame), sink);
        }
        FiltersLayout::Query => {}
    }
}

/// 查询表单在窄屏收进抽屉，入口是标题带里的「筛选」按钮。
pub(super) fn query_trigger(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    if has_query_controls(frame) {
        render_query_trigger(&area(frame), sink);
    }
}

fn details(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let filters = &frame.table.toolbar.filters;
    if filters.is_empty() {
        return;
    }
    let mut active = 0usize;
    let mut controls = Vec::with_capacity(filters.len());
    for filter in filters {
        let prepared = PreparedFilter::new(frame.state, frame.ctx, filter.keys());
        if prepared.is_changed() && filter.summary(&prepared).is_some() {
            active += 1;
        }
        let label = filter.label(&frame.ctx);
        let (control_html, control_assets) = render_with_assets(|s| filter.control(&prepared, s));
        controls.push((label, control_html, control_assets));
    }
    let details_class = ElementKind::TABLE_FILTER_PANEL.default_classes();
    let summary_label = frame.table.toolbar.filter_texts.label.get(&frame.ctx);
    let field_class = ElementKind::FIELD.default_classes();
    let label_class = ElementKind::LABEL.default_classes();
    for (_, _, control_assets) in &controls {
        sink.assets.extend_assets(control_assets);
    }
    let items: Vec<(bool, String, crate::PreEscaped<String>)> = controls
        .into_iter()
        .map(|(label, control_html, _)| {
            let matched = has_matching_inner_label(&control_html, &label);
            (matched, label, crate::PreEscaped(control_html))
        })
        .collect();
    sink.render(crate::view! {
        <details class={details_class}>
            <summary ..summary_attrs(frame.table.toolbar.size)>
                {&summary_label}
                @if active > 0 {
                    <span class="kxed-table-filter-count">{active}</span>
                }
            </summary>
            <div>
                @for (idx, (matched, label, html)) in items.iter().enumerate() key=idx {
                    @if *matched {
                        {html}
                    } else {
                        <div class={field_class}>
                            <span class={label_class}>{label}</span>
                            {html}
                        </div>
                    }
                }
            </div>
        </details>
    });
}

/// 查询表单与浮层筛选自己显示当前值与清除入口，指示带只属于折叠面板排布。
pub(super) fn indicators(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    if layout(frame) == FiltersLayout::Bar {
        render_chips(&area(frame), true, sink);
        return;
    }
    if layout(frame) != FiltersLayout::Panel {
        return;
    }
    let mut tags = Vec::new();
    for filter in &frame.table.toolbar.filters {
        let prepared = PreparedFilter::new(frame.state, frame.ctx, filter.keys());
        if prepared.is_changed()
            && let Some(text) = filter.indicator(&prepared)
        {
            tags.push((text, prepared.clear_url()));
        }
    }
    if tags.is_empty() {
        return;
    }
    let indicator_class = ElementKind::TABLE_FILTER_INDICATOR.default_classes();
    let tag_class = ElementKind::TAG.default_classes();
    let clear_attrs = AttrBag::new()
        .class(ElementKind::LINK.default_classes())
        .attr("href", frame.state.clear_all_filters_url())
        .data("livecell-navigate", "");
    let clear_all = frame.table.toolbar.filter_texts.clear_all.get(&frame.ctx);
    sink.render(crate::view! {
        <div class={indicator_class}>
            @for (idx, (text, clear_url)) in tags.iter().enumerate() key=idx {
                <a class={tag_class} data-livecell-navigate="" href={clear_url}>{text}</a>
            }
            <a ..&clear_attrs>{&clear_all}</a>
        </div>
    });
}

fn has_matching_inner_label(control_html: &str, label: &str) -> bool {
    let trimmed = label.trim();
    if trimmed.is_empty() || !control_html.contains("<label") {
        return false;
    }
    let mut escaped = String::with_capacity(trimmed.len());
    escape_text_into(&mut escaped, trimmed);
    let mut rest = control_html;
    while let Some(pos) = rest.find("<label") {
        rest = &rest[pos + "<label".len()..];
        let Some(open_end) = rest.find('>') else {
            break;
        };
        rest = &rest[open_end + 1..];
        let Some(close_start) = rest.find("</label>") else {
            break;
        };
        let inner = strip_html_comments(&rest[..close_start]);
        if inner == escaped {
            return true;
        }
        rest = &rest[close_start + "</label>".len()..];
    }
    false
}

fn strip_html_comments(mut s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    while let Some(start) = s.find("<!--") {
        out.push_str(&s[..start]);
        s = &s[start + 4..];
        if let Some(end) = s.find("-->") {
            s = &s[end + 3..];
        } else {
            return out;
        }
    }
    out.push_str(s);
    out
}
