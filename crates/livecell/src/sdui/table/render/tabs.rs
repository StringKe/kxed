//! 表格顶部筛选标签栏：每个标签渲染成可分享、可回退的导航链接，带可选角标计数。

use super::{Frame, hooks, toolbar};
use crate::hooks::TableHook;
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, push_style};

/// 独立使用的表格没有标题、标题带又直接挨着白面板时，页签占标题的位置。中间隔着筛选行、查询表单或部件时，选中页签的底线贴不到面板上，页签仍排在面板里或部件之前。
pub(super) fn in_title_band(frame: &Frame<'_>) -> bool {
    let toolbar = &frame.table.toolbar;
    !toolbar.tabs.is_empty()
        && toolbar.page_filters_above.is_none()
        && frame.table.view.heading.is_none()
        && toolbar.below.is_none()
        && !toolbar::has_filter_area(frame)
}

pub(super) fn render(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    hooks::render(frame, TableHook::TabsBefore, sink);
    strip(frame, sink);
    hooks::render(frame, TableHook::TabsAfter, sink);
}

fn strip(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let tabs = &frame.table.toolbar.tabs;
    if tabs.is_empty() {
        return;
    }
    // 标题带里的页签与详情页关联子表的页签同一种外观，共用 tabs.css 的类名。
    let in_band = in_title_band(frame);
    let (bar_class, tab_class) = if in_band {
        push_style(sink, crate::sdui::style!(file: "assets/tabs.css"));
        ("kxed-tab-list", "kxed-tab")
    } else {
        ("kxed-table-tabs", "kxed-table-tab")
    };
    let active_key = tabs.active(frame.state.query().tab()).map(|tab| tab.key());
    let bar_attrs = AttrBag::new()
        .class(bar_class)
        .role("tablist")
        .data("livecell-tabs", "")
        .aria("label", tabs.aria_label(&frame.ctx));
    let items: Vec<(AttrBag, String, Option<String>)> = tabs
        .items()
        .iter()
        .map(|tab| {
            let is_active = active_key == Some(tab.key());
            let label = tab.label(&frame.ctx);
            let mut item_attrs = AttrBag::new()
                .class(tab_class)
                .role("tab")
                .aria("selected", if is_active { "true" } else { "false" })
                .attr("href", frame.state.tab_url(tab.key()))
                .data("livecell-navigate", "")
                .data("tab", tab.key());
            if is_active {
                item_attrs = item_attrs.data("kxed-active", "true");
            }
            (item_attrs, label, tab.badge_text(&frame.ctx))
        })
        .collect();
    sink.render(crate::view! {
        <div ..&bar_attrs>
            @for (idx, (item_attrs, label, badge)) in items.iter().enumerate() key=idx {
                <a ..item_attrs>
                    @if in_band {
                        <span>{label}</span>
                        @if let Some(badge) = badge {
                            <span class="kxed-badge" data-variant="light">{badge}</span>
                        }
                    } else {
                        <span class="kxed-table-tab-label">{label}</span>
                        @if let Some(badge) = badge {
                            <span class="kxed-table-tab-badge">{badge}</span>
                        }
                    }
                </a>
            }
        </div>
    });
}
