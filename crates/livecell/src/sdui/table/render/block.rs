//! 区块容器：标题带、筛选行、白面板与分页条同在一块灰底上。独立使用的表格，页签在没有标题时占标题带的标题位置，否则排在白面板最上面。
//! 列表页的页签一律排在容器外；部件（统计卡与图表）排在容器之前，页面声明筛选在部件之上时筛选行也移到部件之前。

use super::{Frame, action_bar, hooks, pagination, scroll_region, tabs, toolbar};
use crate::hooks::TableHook;
use crate::sdui::{Lazy, RenderSink};

pub(super) fn render(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let below = frame.table.toolbar.below.as_ref();
    let page = frame.table.toolbar.page_filters_above;
    let tabs_above = page.is_some() || below.is_some() || frame.table.toolbar.tabs.is_empty();
    let tabs_in_panel = !tabs_above && !tabs::in_title_band(frame);
    // 内嵌在详情页的列表没有页面排法，有部件时筛选在部件之上。
    let filters_above = page.unwrap_or(below.is_some());
    if tabs_above {
        tabs::render(frame, sink);
    }
    if filters_above {
        toolbar::query_form(frame, sink);
        toolbar::filter_bar(frame, sink);
    }
    if let Some(below) = below {
        below.render(&frame.ctx, sink);
    }
    let body = Lazy::new(|s: &mut RenderSink<'_>| {
        toolbar::render(frame, !filters_above, s);
        if !filters_above {
            toolbar::query_form(frame, s);
        }
        action_bar::render(frame, false, s);
        hooks::render(frame, TableHook::ContentBefore, s);
        let panel = Lazy::new(|inner: &mut RenderSink<'_>| {
            if tabs_in_panel {
                tabs::render(frame, inner);
            }
            scroll_region(frame, inner);
        });
        s.render(crate::view! {
            <div class="kxed-table-panel">{&panel}</div>
        });
        hooks::render(frame, TableHook::ContentAfter, s);
        action_bar::render(frame, true, s);
        if frame.table.rows.selectable {
            s.render(crate::view! {
                <div class="kxed-selection-stats" data-kxed-selection-stats=""></div>
            });
        }
        hooks::render(frame, TableHook::PaginationBefore, s);
        pagination::render(frame, s);
    });
    sink.render(crate::view! {
        <div class="kxed-table-block">{&body}</div>
    });
}
