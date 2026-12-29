//! 表格渲染：工具条、批量操作条、表格本体、汇总行与分页条。渲染是同步的，取数只发生在 mount 与 event，这里只把已经取回的一页记录写成 HTML。

mod action_bar;
mod body;
mod empty;
mod fixed;
mod frame;
mod head;
mod head_groups;
mod hooks;
mod pagination;
mod precompute;
mod summary;
mod tabs;
mod toolbar;

pub(super) use frame::{Frame, toggled_on, visible_columns};
pub(super) use precompute::{ColumnRenderMeta, RowTemplates};

use super::column::{Column, TableColumn, css_length};
use super::component::Table;
use crate::hooks::TableHook;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, Style, push_assets, push_style};
use std::collections::HashSet;

/// 树形、展开行、固定列与加载遮罩的样式。只在渲染表格时挂上，没有表格的页面不加载它。
fn table_view_style() -> Style {
    crate::sdui::style!(file: "assets/table-view.css")
}

pub(super) fn render(table: &Table, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    if crate::sdui::schema::nested::collecting(ctx) {
        collect_fields(table, ctx, sink);
        return;
    }
    crate::sdui::bundles::push_sdui_components(sink);
    crate::sdui::bundles::push_table_grid(sink);
    crate::sdui::bundles::push_ui_extras(sink);
    let selected = table.state.selected(ctx);
    let summary = table.state.selection_summary(&selected);
    let columns = visible_columns(table, ctx);
    let tree = table.state.is_tree();
    let reorderable = table.rows.reorderable.get(ctx);
    let expandable = table.view.expand.is_some();
    let leading = u32::from(table.rows.selectable) + u32::from(reorderable) + u32::from(expandable);
    let fixed = fixed::FixedLayout::compute(table, &table.state, &columns, leading);
    let row_entry = table.rows.record_url.is_some() || table.rows.record_action.is_some();
    let stack_title = title_position(table, &columns, row_entry);
    let col_meta = columns
        .iter()
        .enumerate()
        .map(|(pos, col)| {
            ColumnRenderMeta::compute(
                col.column(),
                &fixed.sticky_cols[pos],
                row_entry && stack_title == Some(pos),
            )
        })
        .collect();
    let header_labels = columns
        .iter()
        .map(|column| column.column().header_label(ctx))
        .collect();
    let sort_urls = columns
        .iter()
        .any(|column| column.column().sortable)
        .then(|| table.state.sort_url_template());
    let row_labels = fixed::RowLabels::compute(table, ctx, tree, reorderable);
    let estimated_bytes = 2048
        + summary
            .visible_rows
            .saturating_mul(440 + columns.len().saturating_mul(240));
    sink.buf.reserve(estimated_bytes);
    let selected_target = if table.rows.selectable {
        table.state.selected_target()
    } else {
        String::new()
    };
    let expanded_target = if tree {
        table.state.expanded_target()
    } else {
        String::new()
    };
    let details_target = if expandable {
        table.state.details_target()
    } else {
        String::new()
    };
    let row_templates = RowTemplates::build(
        table.rows.selectable,
        tree,
        &row_labels,
        &selected_target,
        &expanded_target,
    );
    let tree_indent = css_length(&table.view.tree_indent).unwrap_or("1.25rem");
    let frame = Frame {
        table,
        state: &table.state,
        ctx: *ctx,
        columns,
        col_meta,
        selected,
        check_states: summary.check_states,
        loaded_count: summary.loaded_count,
        all_selected: summary.all_selected,
        any_selected: summary.any_selected,
        added: table
            .rows
            .added
            .as_ref()
            .map_or_else(HashSet::new, |keys| keys.get(ctx).into_iter().collect()),
        field_root: table.state.field_root(),
        selected_target,
        details_target,
        tree_indent,
        tree,
        reorderable,
        fixed,
        stack_title,
        header_labels,
        sort_urls,
        row_labels,
        row_templates,
    };

    hooks::render(&frame, TableHook::WrapBefore, sink);

    let mut wrap_attrs = AttrBag::new()
        .class(ElementKind::TABLE_WRAP.default_classes())
        .data("livecell-key", format!("table:{}", frame.state.table()));
    if table.rows.selectable {
        // 行选择按最近的 data-livecell-field 收集 array 形状，选中框分散在各行，承载它的元素必须包住整张表。
        wrap_attrs = wrap_attrs.data("livecell-field", frame.state.selected_path());
    }
    if frame.state.status().is_loading() && !frame.state.records().is_empty() {
        wrap_attrs = wrap_attrs.aria("busy", "true");
    }
    if frame.reorderable {
        wrap_attrs = wrap_attrs.data("livecell-reorder", frame.state.reorder_action());
    }
    wrap_attrs = toolbar::query_wrap_attrs(&frame, wrap_attrs);

    let wrap_body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        toolbar::write_query_wrap_state(&frame, s);
        crate::sdui::schema::render_wrapped_slot("kxed-table-header", &table.header, &frame.ctx, s);
        hooks::render(&frame, TableHook::TabsBefore, s);
        tabs::render(&frame, s);
        hooks::render(&frame, TableHook::TabsAfter, s);
        toolbar::query_form(&frame, s);
        toolbar::render(&frame, s);
        hooks::render(&frame, TableHook::FilterIndicatorsBefore, s);
        toolbar::indicators(&frame, s);
        hooks::render(&frame, TableHook::FilterIndicatorsAfter, s);
        action_bar::render(&frame, false, s);
        hooks::render(&frame, TableHook::ContentBefore, s);
        scroll_region(&frame, s);
        hooks::render(&frame, TableHook::ContentAfter, s);
        action_bar::render(&frame, true, s);
        if frame.table.rows.selectable {
            selection_stats(s);
        }
        hooks::render(&frame, TableHook::PaginationBefore, s);
        pagination::render(&frame, s);
        crate::sdui::schema::render_wrapped_slot("kxed-table-footer", &table.footer, &frame.ctx, s);
    });
    sink.render(crate::view! {
        <div ..&wrap_attrs>{&wrap_body}</div>
    });

    push_assets(sink, &table.assets);
    if !table.state.records().is_empty() {
        for column in &frame.columns {
            push_assets(sink, &column.column().assets);
        }
    }
    push_style(sink, table_view_style());
    if table.view.stack_narrow {
        push_style(sink, crate::sdui::style!(file: "assets/table-stack.css"));
    }

    hooks::render(&frame, TableHook::WrapAfter, sink);
}

/// 标题列在可见列里的位置，整行链接与窄屏卡片标题都落在它上面；窄屏收起的列不算。
fn title_position(table: &Table, columns: &[&dyn TableColumn], row_entry: bool) -> Option<usize> {
    let shown = |found: &dyn Fn(&Column) -> bool| {
        columns.iter().position(|column| {
            let chrome = column.column();
            !chrome.narrow_hidden && found(chrome)
        })
    };
    // 整行入口认声明的主列。它被列设置或标签页收起后改落到能承载链接的列，否则整行失去唯一入口。
    let declared = row_entry.then(|| {
        let all = || table.columns.iter().map(|column| column.column());
        all()
            .find(|column| column.record_title && !column.narrow_hidden)
            .or_else(|| all().find(|column| !column.narrow_hidden))
    });
    declared
        .flatten()
        .and_then(|title| shown(&|column| column.name == title.name))
        .or_else(|| shown(&|column| column.record_title))
        .or_else(|| shown(&|column| !row_entry || (column.record_link && column.url.is_none())))
        .or_else(|| shown(&|_| true))
}

/// 收集态只遍历可能包含表单字段或弹窗的筛选区与动作槽位，跳过数据行、表头、汇总与分页 HTML 渲染。
fn collect_fields(table: &Table, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    use super::filter::PreparedFilter;
    for filter in &table.toolbar.filters {
        let prepared = PreparedFilter::new(&table.state, *ctx, filter.keys());
        filter.control(&prepared, sink);
    }
    if let Some(search) = &table.toolbar.advanced_search {
        for filter in search.all_filters() {
            let prepared = PreparedFilter::new(&table.state, *ctx, filter.keys());
            filter.control(&prepared, sink);
        }
    }
    if let Some(header) = &table.header {
        header.render(ctx, sink);
    }
    if let Some(slot) = &table.toolbar.extra {
        slot.render(ctx, sink);
    }
    if let Some(source) = &table.toolbar.actions {
        source.get(ctx).render(ctx, sink);
    }
    if let Some(source) = &table.rows.bulk_actions {
        source.get(ctx).render(ctx, sink);
    }
    if let Some(footer) = &table.footer {
        footer.render(ctx, sink);
    }
}

/// 横向滚动与固定表头都在这个区域里发生。能横向滚动时 Alpine 按滚动位置标出两侧阴影，固定列只有在确实被内容压住的那一侧才显示阴影。
fn scroll_region(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let view = &frame.table.view;
    let label = frame.table.caption.as_ref().map_or_else(
        || frame.ctx.sdui("sdui-table"),
        |caption| caption.get(&frame.ctx),
    );
    let mut region = AttrBag::new()
        .class("kxed-table-scroll")
        .role("region")
        .aria("label", label)
        .tabindex(0);
    let height = view.max_height.as_deref().and_then(css_length);
    if let Some(height) = height {
        region = region
            .attr("style", format!("max-height:{height}"))
            .data("max-height", "");
    }
    let horizontal = view.min_width.is_some()
        || frame.has_fixed()
        || (view.scroll_x_enabled && frame.columns.len() >= 6);
    if horizontal || height.is_some() {
        region = region.data("overflow", "auto");
    }
    if horizontal {
        region = region
            .attr("x-data", "kxedScrollShadow()")
            .attr("x-on:scroll.passive", "sync($el)")
            .attr("x-on:resize.window", "sync($el)")
            .attr("x-bind:data-shadow-start", "start")
            .attr("x-bind:data-shadow-end", "end");
        if frame.has_content_sized_actions() {
            region = region.attr("x-bind:style", "actions");
        }
    }
    let content = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        table_element(frame, s);
    });
    sink.render(crate::view! {
        <div ..&region>{&content}</div>
    });
}

fn selection_stats(sink: &mut RenderSink<'_>) {
    sink.render(crate::view! {
        <div class="kxed-selection-stats" aria-live="polite" data-kxed-selection-stats=""></div>
    });
}

fn table_element(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let mut attrs = AttrBag::new()
        .class(ElementKind::TABLE.default_classes())
        .data("density", frame.density().as_str());
    // 半选的父行、收起的子行与别的页上的选中项在 DOM 里没有 `:checked`，点行脚本认这个标记。
    if frame.table.rows.selectable && !frame.selected.is_empty() {
        attrs = attrs.data("kxed-has-selection", "");
    }
    if frame.table.view.max_height.is_some() {
        attrs = attrs.data("sticky-head", "");
    }
    if frame.table.view.stack_narrow {
        attrs = attrs.data("stack", "narrow");
    }
    if frame.table.view.sticky_header {
        attrs = attrs.data("sticky-page", "");
    }
    let mut style = Vec::new();
    if let Some(width) = frame.table.view.min_width.as_deref().and_then(css_length) {
        style.push(format!("min-width:{width}"));
    }
    if let Some(offset) = (frame.table.view.sticky_header)
        .then(|| {
            frame
                .table
                .view
                .sticky_header_offset
                .as_deref()
                .and_then(css_length)
        })
        .flatten()
    {
        style.push(format!("--kxed-table-sticky-top:{offset}"));
    }
    if !style.is_empty() {
        attrs = attrs.attr("style", style.join(";"));
    }
    let caption_text = frame.table.caption.as_ref().map(|c| c.get(&frame.ctx));
    let caption_ref = caption_text.as_deref();
    let sections = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        head::render(frame, s);
        body::render(frame, s);
        summary::footer(frame, s);
    });
    sink.render(crate::view! {
        <table ..&attrs>
            @if let Some(caption) = caption_ref {
                <caption>{caption}</caption>
            }
            {&sections}
        </table>
    });
}
