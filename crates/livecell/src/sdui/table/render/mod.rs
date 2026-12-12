//! 表格渲染：工具条、批量操作条、表格本体、汇总行与分页条。渲染是同步的，取数只发生在 mount 与 event，这里只把已经取回的一页记录写成 HTML。

mod action_bar;
mod body;
mod empty;
mod fixed;
mod head;
mod head_groups;
mod hooks;
mod pagination;
mod summary;
mod tabs;
mod toolbar;

use super::column::{css_length, Column, ColumnFixed, TableColumn};
use super::component::Table;
use super::query::TableDensity;
use super::state::{RowCheckState, TableState};
use crate::hooks::TableHook;
use crate::sdui::action_bar::ActionBarPosition;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{push_assets, push_style, AttrBag, AttrBagExt, RenderSink, Style};
use std::collections::{HashMap, HashSet};

/// 树形、展开行、密度、固定列与加载遮罩的样式。只在渲染表格时挂上，没有表格的页面不加载它。
pub fn table_view_style() -> Style {
    crate::sdui::style!(file: "assets/table-view.css")
}

/// 一次渲染共享的只读上下文。
pub(super) struct Frame<'a> {
    pub table: &'a Table,
    pub state: &'a TableState,
    pub ctx: ClosureCtx<'a>,
    pub columns: Vec<&'a dyn TableColumn>,
    pub selected: Vec<String>,
    pub check_states: HashMap<&'a str, RowCheckState>,
    /// 刚新增、需要高亮一次的行 key。
    pub added: HashSet<String>,
    /// 本表在 field store 里的命名空间，行内编辑路径以它为前缀。
    pub field_root: String,
    pub tree: bool,
    pub reorderable: bool,
    pub(in crate::sdui::table::render) fixed: fixed::FixedLayout,
    pub stack_title: Option<usize>,
    pub header_labels: Vec<String>,
    pub(in crate::sdui::table::render) row_labels: fixed::RowLabels,
}

impl Frame<'_> {
    /// 表格总列数，空态与错误态的 colspan 用它铺满整行。
    pub fn span(&self) -> u32 {
        u32::try_from(self.columns.len())
            .unwrap_or(u32::MAX)
            .saturating_add(self.leading())
            .saturating_add(u32::from(self.table.rows.actions.is_some()))
    }

    /// 数据列之前还有几列：拖拽把手、展开按钮与行选择各占一列，按这个顺序排列。
    pub fn leading(&self) -> u32 {
        u32::from(self.table.rows.selectable)
            + u32::from(self.reorderable)
            + u32::from(self.is_expandable())
    }

    /// 堆叠成卡片时做标题的列：第一个窄屏仍显示的数据列。
    pub fn stack_title(&self) -> Option<usize> {
        self.stack_title
    }

    pub fn header_label(&self, position: usize) -> &str {
        self.header_labels.get(position).map_or("", String::as_str)
    }

    pub fn is_expandable(&self) -> bool {
        self.table.view.expand.is_some()
    }

    /// 本表是否有任何一列声明了汇总。没有的话连 `<tfoot>` 都不出现。
    pub fn has_summary(&self) -> bool {
        self.columns
            .iter()
            .any(|column| column.column().summary.is_some())
    }

    pub fn density(&self) -> TableDensity {
        self.state
            .query()
            .density()
            .unwrap_or(self.table.view.density)
    }
}

pub(super) fn render(table: &Table, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let selected = table.state.selected(ctx);
    let check_states = table.state.check_states(&selected);
    let columns = visible_columns(table, ctx);
    let tree = table.state.is_tree();
    let reorderable = table.rows.reorderable.get(ctx);
    let leading = u32::from(table.rows.selectable)
        + u32::from(reorderable)
        + u32::from(table.view.expand.is_some());
    let fixed = fixed::FixedLayout::compute(table, &table.state, &columns, leading);
    let stack_title = columns
        .iter()
        .position(|column| !column.column().narrow_hidden);
    let header_labels = columns
        .iter()
        .map(|column| column.column().header_label(ctx))
        .collect();
    let row_labels = fixed::RowLabels::compute(table, ctx, tree, reorderable);
    let frame = Frame {
        table,
        state: &table.state,
        ctx: *ctx,
        columns,
        selected,
        check_states,
        added: table
            .rows
            .added
            .as_ref()
            .map_or_else(HashSet::new, |keys| keys.get(ctx).into_iter().collect()),
        field_root: table.state.field_root(),
        tree,
        reorderable,
        fixed,
        stack_title,
        header_labels,
        row_labels,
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
        hooks::render(&frame, TableHook::TabsBefore, s);
        tabs::render(&frame, s);
        hooks::render(&frame, TableHook::TabsAfter, s);
        toolbar::query_form(&frame, s);
        toolbar::render(&frame, s);
        hooks::render(&frame, TableHook::FilterIndicatorsBefore, s);
        toolbar::indicators(&frame, s);
        hooks::render(&frame, TableHook::FilterIndicatorsAfter, s);
        action_bar::render(&frame, ActionBarPosition::Top, s);
        hooks::render(&frame, TableHook::ContentBefore, s);
        scroll_region(&frame, s);
        hooks::render(&frame, TableHook::ContentAfter, s);
        action_bar::render(&frame, ActionBarPosition::Bottom, s);
        if frame.table.rows.selectable {
            selection_stats(s);
        }
        hooks::render(&frame, TableHook::PaginationBefore, s);
        pagination::render(&frame, s);
    });
    sink.render(crate::view! {
        <div ..&wrap_attrs>{&wrap_body}</div>
    });

    push_assets(sink, &table.assets);
    push_style(sink, table_view_style());
    if table.view.stack_narrow {
        push_style(sink, crate::sdui::style!(file: "assets/table-stack.css"));
    }

    hooks::render(&frame, TableHook::WrapAfter, sink);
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
        region = region.attr("style", format!("max-height:{height}"));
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

/// 这一次渲染要出现哪些列：先看列自己的 `visible`，再看列显隐开关，最后按列设置的顺序排列，起始侧固定列排到最前、末尾侧固定列排到最后。`visible` 的求值上下文是表级而不是行级。
pub(super) fn visible_columns<'a>(
    table: &'a Table,
    ctx: &ClosureCtx<'_>,
) -> Vec<&'a dyn TableColumn> {
    let tab_columns = table
        .toolbar
        .tabs
        .active(table.state.query().tab())
        .and_then(|tab| tab.column_names());
    let mut columns: Vec<&'a dyn TableColumn> = table
        .columns
        .iter()
        .map(|column| &**column)
        .filter(|column: &&dyn TableColumn| {
            let chrome = column.column();
            let in_tab =
                tab_columns.is_none_or(|allowed| allowed.iter().any(|name| name == &chrome.name));
            in_tab && chrome.visible.get(ctx) && toggled_on(table, chrome)
        })
        .collect();
    if let Some(order) = table.state.query().column_order() {
        let rank = |name: &str| {
            order
                .iter()
                .position(|item| item == name)
                .unwrap_or(order.len())
        };
        columns.sort_by_key(|column| rank(&column.column().name));
    } else if let Some(tab_order) = tab_columns {
        let rank = |name: &str| {
            tab_order
                .iter()
                .position(|item| item == name)
                .unwrap_or(tab_order.len())
        };
        columns.sort_by_key(|column| rank(&column.column().name));
    }
    columns.sort_by_key(|column| {
        let chrome = column.column();
        let pin = match table.state.query().pinned_column(&chrome.name) {
            Some(override_pin) => override_pin,
            None => chrome.fixed,
        };
        match pin {
            Some(ColumnFixed::Start) => 0,
            None => 1,
            Some(ColumnFixed::End) => 2,
        }
    });
    columns
}

fn selection_stats(sink: &mut RenderSink<'_>) {
    sink.render(crate::view! {
        <div class="kxed-selection-stats" aria-live="polite" data-kxed-selection-stats=""></div>
    });
}

pub(super) fn toggled_on(table: &Table, column: &Column) -> bool {
    !column.toggleable
        || table
            .state
            .query()
            .is_column_visible(&column.name, column.toggled_hidden)
}

fn table_element(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let mut attrs = AttrBag::new()
        .class(ElementKind::TABLE.default_classes())
        .data("density", frame.density().as_str());
    if frame.table.view.max_height.is_some() {
        attrs = attrs.data("sticky-head", "");
    }
    if frame.table.view.stack_narrow {
        attrs = attrs.data("stack", "narrow");
    }
    if let Some(width) = frame.table.view.min_width.as_deref().and_then(css_length) {
        attrs = attrs.attr("style", format!("min-width:{width}"));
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
