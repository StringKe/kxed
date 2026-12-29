//! 业务高级搜索表单的 DOM 渲染：分组栅格、纯客户端页签与草稿模式控件。

use super::{AdvancedSearch, FilterSection, SearchBlock, SearchEntry, SearchTabs};
use crate::sdui::directive::Directive;
use crate::sdui::schema::ElementKind;
use crate::sdui::table::filter::layout::{FilterArea, write_field};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, push_style};

impl AdvancedSearch {
    pub(crate) fn render(&self, area: &FilterArea<'_>, sink: &mut RenderSink<'_>) {
        let key = format!("advanced-search:{}", area.state.table());
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            for (index, block) in self.blocks.iter().enumerate() {
                match block {
                    SearchBlock::Entries { columns, entries } => {
                        render_grid(area, *columns, entries, s);
                    }
                    SearchBlock::Section(section) => render_section(area, section, s),
                    SearchBlock::Tabs(tabs) => render_tabs(area, tabs, index, s),
                }
            }
        });
        sink.render(crate::view! {
            <div class="kxed-advanced-search" data-livecell-key={&key}>{&body}</div>
        });
    }
}

fn render_section(area: &FilterArea<'_>, section: &FilterSection, sink: &mut RenderSink<'_>) {
    let title = section.title.get(&area.ctx);
    let desc = section.description.as_ref().map(|d| d.get(&area.ctx));
    let body = Lazy::new(|s: &mut RenderSink<'_>| {
        if !section.entries.is_empty() {
            render_grid(area, section.columns, &section.entries, s);
        }
        for (idx, tabs) in section.tabs.iter().enumerate() {
            render_tabs(area, tabs, idx, s);
        }
    });
    sink.render(crate::view! {
        <section class="kxed-advanced-search-section">
            <div class="kxed-advanced-search-section-head">
                <h3 class="kxed-advanced-search-section-title">{&title}</h3>
                @if let Some(description) = desc.as_deref().filter(|t| !t.is_empty()) {
                    <p class="kxed-advanced-search-section-desc">{description}</p>
                }
            </div>
            {&body}
        </section>
    });
}

fn render_grid(
    area: &FilterArea<'_>,
    columns: u8,
    entries: &[SearchEntry],
    sink: &mut RenderSink<'_>,
) {
    let style = format!("--kxed-search-columns: {}", columns.max(1));
    let items = Lazy::new(|s: &mut RenderSink<'_>| {
        for entry in entries {
            let filter = &*entry.filter;
            let prepared = area.prepared(filter).drafting();
            let mut item_attrs = AttrBag::new().class("kxed-advanced-search-item");
            if entry.full_width {
                item_attrs = item_attrs.class("kxed-advanced-search-item-full");
            }
            let inner = Lazy::new(|cell: &mut RenderSink<'_>| {
                if filter.is_outer_label_hidden() {
                    filter.control(&prepared, cell);
                } else {
                    let label = filter.label(&area.ctx);
                    write_field(&label, false, |c| filter.control(&prepared, c), cell);
                }
            });
            s.render(crate::view! {
                <div ..&item_attrs>{&inner}</div>
            });
        }
    });
    sink.render(crate::view! {
        <div class="kxed-advanced-search-grid" style={&style}>{&items}</div>
    });
}

fn render_tabs(
    area: &FilterArea<'_>,
    tabs: &SearchTabs,
    block_index: usize,
    sink: &mut RenderSink<'_>,
) {
    if tabs.tabs.is_empty() {
        return;
    }
    crate::sdui::bundles::push_sdui_components(sink);
    crate::sdui::bundles::push_ui_extras(sink);
    push_style(sink, crate::sdui::style!(file: "assets/tabs.css"));
    let prefix = format!(
        "kxed-search-tab-{}-{}-{block_index}",
        area.state.table(),
        tabs.name
    );
    let root_attrs = AttrBag::new()
        .class(ElementKind::TABS.default_classes())
        .attr("x-data", "kxedTabs({active: 0})")
        .data("livecell-key", format!("search-tabs:{prefix}"));
    let list_attrs = AttrBag::new()
        .class(ElementKind::TAB_LIST.default_classes())
        .role("tablist")
        .data("livecell-tabs", "");
    let nav = Lazy::new(|s: &mut RenderSink<'_>| {
        for (idx, tab) in tabs.tabs.iter().enumerate() {
            let label = tab.label.get(&area.ctx);
            let tab_id = format!("{prefix}-tab-{idx}");
            let panel_id = format!("{prefix}-panel-{idx}");
            let attrs = AttrBag::new()
                .id(&tab_id)
                .class(ElementKind::TAB.default_classes())
                .attr("type", "button")
                .role("tab")
                .aria("selected", if idx == 0 { "true" } else { "false" })
                .aria("controls", &panel_id)
                .tabindex(if idx == 0 { 0 } else { -1 })
                .directive("x-on:click", format!("activate({idx})"))
                .directive("x-bind:aria-selected", format!("active === {idx}"))
                .directive("x-bind:tabindex", format!("active === {idx} ? 0 : -1"));
            s.render(crate::view! {
                <button ..&attrs>{&label}</button>
            });
        }
    });
    let panels = Lazy::new(|s: &mut RenderSink<'_>| {
        for (idx, tab) in tabs.tabs.iter().enumerate() {
            let tab_id = format!("{prefix}-tab-{idx}");
            let panel_id = format!("{prefix}-panel-{idx}");
            let mut panel_attrs = AttrBag::new()
                .id(&panel_id)
                .class(ElementKind::TAB_PANEL.default_classes())
                .role("tabpanel")
                .aria("labelledby", &tab_id)
                .directive("x-show", format!("active === {idx}"));
            if idx != 0 {
                panel_attrs = panel_attrs.attr("x-cloak", "");
            }
            let grid = Lazy::new(|inner: &mut RenderSink<'_>| {
                render_grid(area, tab.columns, &tab.entries, inner);
            });
            s.render(crate::view! {
                <div ..&panel_attrs>{&grid}</div>
            });
        }
    });
    sink.render(crate::view! {
        <div ..&root_attrs>
            <div ..&list_attrs>{&nav}</div>
            {&panels}
        </div>
    });
}
