//! 顶部查询卡片（3 列横向左标签栅格）：首行默认展开高频条件，右侧固定「查询」「重置」，底部居中原地「展开 / 收起」。
//! 窄屏收成底部抽屉，开合复用 `kxedDrawer` 在前端即时生效，随下一次真实请求回传。

use super::query_drawer::{
    PANEL_REF, scope_attrs, sheet_open, shown, trigger, write_backdrop, write_head,
    write_scope_state,
};
use super::{
    FilterArea, QuerySearchMeta, chips, filter_advanced_style, filter_layout_style, modal,
    write_action_button, write_submit_button,
};
use crate::sdui::icons;
use crate::sdui::overlay::mark_open;
use crate::sdui::schema::ElementKind;
use crate::sdui::table::state::FILTER_RESET;
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, push_style};

const WIDE_PLACEHOLDER: usize = 24;

pub(crate) fn render(area: &FilterArea<'_>, sink: &mut RenderSink<'_>) -> bool {
    if area.filters.is_empty() && !area.show_advanced_modal() && area.search.is_none() {
        return false;
    }
    crate::sdui::bundles::push_sdui_components(sink);
    push_style(sink, filter_layout_style());
    if area.show_advanced_modal() {
        push_style(sink, filter_advanced_style());
    }
    if area.trigger {
        let attrs = scope_attrs(area, AttrBag::new().class("kxed-query-filter-scope"));
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            write_scope_state(area, s);
            trigger(area, s);
            write_sheet(area, s);
            chips::render(area, true, s);
        });
        sink.render(crate::view! {
            <div ..&attrs>{&body}</div>
        });
    } else {
        write_sheet(area, sink);
        chips::render(area, true, sink);
    }
    true
}

fn visible_filter_quota(area: &FilterArea<'_>) -> usize {
    if area.search.is_some() {
        area.visible.saturating_sub(1)
    } else {
        area.visible
    }
}

fn is_folded_index(
    area: &FilterArea<'_>,
    index: usize,
    explicit_advanced: bool,
    visible_quota: usize,
) -> bool {
    if explicit_advanced {
        area.filters[index].is_advanced()
    } else {
        index >= visible_quota
    }
}

fn write_sheet(area: &FilterArea<'_>, sink: &mut RenderSink<'_>) {
    write_backdrop(area, sink);
    let open = area.state.is_filters_open();
    let explicit_advanced = area.has_explicit_advanced();
    let visible_quota = visible_filter_quota(area);
    let collapsible = if explicit_advanced {
        area.filters.iter().any(|f| f.is_advanced())
    } else {
        area.filters.len() > visible_quota
    };
    let hidden_active = if collapsible && !open {
        area.filters
            .iter()
            .enumerate()
            .filter(|(idx, f)| {
                is_folded_index(area, *idx, explicit_advanced, visible_quota)
                    && f.summary(&area.prepared(&***f)).is_some()
            })
            .count()
    } else {
        0
    };
    if hidden_active > 0 {
        push_style(sink, filter_advanced_style());
    }
    let id = area.id("query-filter");
    let mut form_attrs = shown(
        AttrBag::new()
            .id(&id)
            .class(ElementKind::QUERY_FILTER.default_classes())
            .tabindex(-1)
            .role("search")
            .aria("label", area.text(&area.texts.label)),
        sheet_open(area),
    )
    .attr("x-ref", PANEL_REF)
    .attr("x-on:keydown.escape.window", "kxedEscape($event)")
    .attr("x-on:keydown.tab.window", "kxedTrap($event)")
    .data("kxed-filter-form", "")
    .data(
        "kxed-expanded",
        if collapsible && open { "true" } else { "false" },
    )
    .data(
        "livecell-key",
        format!("query-filter:{}", area.state.table()),
    );
    form_attrs = mark_open(form_attrs, sheet_open(area));
    let cells = area.filters.len() + usize::from(area.search.is_some());
    if let Some(cols) = area.columns.filter(|c| *c > 0) {
        form_attrs = form_attrs.data("columns", cols.to_string());
    } else if (1..3).contains(&cells) {
        form_attrs = form_attrs
            .data("columns", cells.to_string())
            .data("fit", "");
    }

    let head_view = Lazy::new(|s: &mut RenderSink<'_>| write_head(area, s));
    let fields_view = Lazy::new(|s: &mut RenderSink<'_>| {
        if let Some(search) = &area.search {
            write_search_cell(area, search, s);
        }
        for (index, filter) in area.filters.iter().enumerate() {
            let prepared = area.prepared(&**filter).drafting();
            let folded = collapsible
                && !open
                && is_folded_index(area, index, explicit_advanced, visible_quota);
            let label = filter.label(&area.ctx);
            write_query_cell(
                &label,
                folded,
                filter.is_outer_label_hidden(),
                |inner| filter.control(&prepared, inner),
                s,
            );
        }
    });
    let actions_class = ElementKind::QUERY_FILTER_ACTIONS.default_classes();
    let actions_body = Lazy::new(|s: &mut RenderSink<'_>| {
        write_submit_button(area, &area.text(&area.texts.submit), s);
        write_action_button(area, &area.text(&area.texts.reset), FILTER_RESET, false, s);
        if let Some(label) = &area.refresh {
            crate::sdui::Button::make(label.as_str())
                .variant_default()
                .icon(icons::refresh())
                .action(area.state.reload_action())
                .render_with_context(&area.ctx, s);
        }
        if area.show_advanced_modal()
            && let Some(search) = area.advanced_search
        {
            modal::render(area, search, s);
        }
    });
    let toggle_view = Lazy::new(|s: &mut RenderSink<'_>| {
        if collapsible {
            write_toggle(area, &id, open, hidden_active, s);
        }
    });

    sink.render(crate::view! {
        <div ..&form_attrs>
            {&head_view}
            <div class="kxed-query-filter-main">
                <div class="kxed-query-filter-fields">{&fields_view}</div>
                <div class={actions_class}>{&actions_body}</div>
            </div>
            @if collapsible {
                <div class="kxed-query-filter-toggle-wrap">{&toggle_view}</div>
            }
        </div>
    });
}

fn write_search_cell(area: &FilterArea<'_>, meta: &QuerySearchMeta, sink: &mut RenderSink<'_>) {
    let input_attrs = AttrBag::new()
        .class(ElementKind::INPUT.default_classes())
        .attr("type", "search")
        .attr("value", area.state.effective_search())
        .attr("placeholder", &meta.placeholder)
        .aria("label", &meta.placeholder)
        .data("livecell-model", area.state.draft_search_target());
    // 非 ASCII 字符按两格宽估算；占位超过一格放得下的长度时，搜索格占两列，占位不被截断。
    let width: usize = meta
        .placeholder
        .chars()
        .map(|c| if c.is_ascii() { 1 } else { 2 })
        .sum();
    let class = if width > WIDE_PLACEHOLDER {
        "kxed-query-filter-cell kxed-query-filter-cell-search kxed-query-filter-cell-wide"
    } else {
        "kxed-query-filter-cell kxed-query-filter-cell-search"
    };
    // 清除键是一次导航：只去掉搜索词，已生效的其他条件保留；只在服务端已生效的搜索词非空时出现。
    let clear = (!area.state.effective_search().is_empty()).then(|| {
        crate::sdui::close_link(
            area.ctx.sdui("sdui-clear"),
            crate::sdui::Size::Sm,
            crate::sdui::CloseVariant::Transparent,
            AttrBag::new()
                .class("kxed-query-search-clear")
                .attr("href", area.state.clear_search_url())
                .data("livecell-navigate", ""),
        )
    });
    sink.render(crate::view! {
        <div class={class}>
            <span class="kxed-query-filter-label" title={&meta.label}>{&meta.label}</span>
            <div class="kxed-query-filter-control">
                <div class="kxed-input-wrap">
                    <span class="kxed-query-search-icon" aria-hidden="true">{crate::sdui::icons::search()}</span>
                    <input ..&input_attrs>
                    {&clear}
                </div>
            </div>
        </div>
    });
}

fn write_query_cell(
    label: &str,
    hidden: bool,
    composite: bool,
    write_control: impl Fn(&mut RenderSink<'_>),
    sink: &mut RenderSink<'_>,
) {
    let mut attrs = AttrBag::new().class("kxed-query-filter-cell");
    if composite {
        attrs = attrs.class("kxed-query-filter-cell-composite");
    }
    if hidden {
        attrs = attrs.bool_attr("hidden", true);
    }
    let control = Lazy::new(write_control);
    if composite {
        sink.render(crate::view! {
            <div ..&attrs>
                <div class="kxed-query-filter-control">{&control}</div>
            </div>
        });
    } else {
        sink.render(crate::view! {
            <div ..&attrs>
                <span class="kxed-query-filter-label" title={label}>{label}</span>
                <div class="kxed-query-filter-control">{&control}</div>
            </div>
        });
    }
}

/// 底部居中「展开 / 收起」挂耳按钮：写绝对布尔值保证重挂与连点幂等。
fn write_toggle(
    area: &FilterArea<'_>,
    controls: &str,
    open: bool,
    hidden_active: usize,
    sink: &mut RenderSink<'_>,
) {
    let label = if open {
        area.text(&area.texts.collapse)
    } else {
        area.text(&area.texts.expand)
    };
    let chevron = if open {
        icons::chevron_up()
    } else {
        icons::chevron_down()
    };
    let attrs = AttrBag::new()
        .class("kxed-query-filter-toggle")
        .attr("type", "button")
        .aria("expanded", if open { "true" } else { "false" })
        .aria("controls", controls)
        .data("livecell-update", area.state.filters_open_target())
        .data("livecell-update-value", (!open).to_string());
    sink.render(crate::view! {
        <button ..&attrs>
            <span>{&label}</span>
            {&chevron}
            @if !open && hidden_active > 0 {
                <span class="kxed-query-filter-hidden-count">{hidden_active}</span>
            }
        </button>
    });
}
