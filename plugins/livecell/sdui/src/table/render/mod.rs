//! 表格渲染：工具条、批量操作条、表格本体、汇总行与分页条。渲染是同步的，取数只发生在 mount 与 event，
//! 这里只把已经取回的一页记录写成 HTML。

mod action_bar;
mod body;
mod empty;
mod fixed;
mod head;
mod pagination;
mod summary;
mod toolbar;

use super::column::{css_length, Column, ColumnFixed, TableColumn};
use super::component::Table;
use super::query::TableDensity;
use super::state::TableState;
use crate::action_bar::ActionBarPosition;
use crate::schema::{ClosureCtx, ElementKind};
use crate::{Html, HtmlButton, HtmlCaption, HtmlDiv, HtmlTable, Style, ToHtml};

/// 树形、展开行、密度、固定列与加载遮罩的样式。只在渲染表格时挂上，没有表格的页面不加载它。
pub fn table_view_style() -> Style {
    crate::style!(file: "assets/table-view.css")
}

/// 一次渲染共享的只读上下文。
pub(super) struct Frame<'a> {
    pub table: &'a Table,
    pub state: &'a TableState,
    pub ctx: ClosureCtx<'a>,
    pub columns: Vec<&'a dyn TableColumn>,
    pub selected: Vec<String>,
    /// 本表在 field store 里的命名空间，行内编辑路径以它为前缀。
    pub field_root: String,
    pub tree: bool,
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
            + u32::from(self.table.rows.reorderable)
            + u32::from(self.expandable())
    }

    pub fn expandable(&self) -> bool {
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

pub(super) fn render(table: &Table, ctx: &ClosureCtx<'_>) -> Html {
    let frame = Frame {
        table,
        state: &table.state,
        ctx: *ctx,
        columns: visible_columns(table, ctx),
        selected: table.state.selected(ctx),
        field_root: table.state.field_root(),
        tree: table.state.is_tree(),
    };
    let mut wrap = HtmlDiv::new()
        .class(ElementKind::TABLE_WRAP.default_classes())
        .data("livecell-key", format!("table:{}", frame.state.table()));
    if table.rows.selectable {
        // 行选择按最近的 data-livecell-field 收集 array 形状，选中框分散在各行，
        // 承载它的元素必须包住整张表。
        wrap = wrap.data("livecell-field", frame.state.selected_path());
    }
    if frame.state.status().is_loading() && !frame.state.records().is_empty() {
        wrap = wrap.aria("busy", "true");
    }
    if table.rows.reorderable {
        wrap = wrap
            .attr("x-data", "{kxedFrom:null}")
            .child(reorder_commit(&frame));
    }
    if let Some(form) = toolbar::query_form(&frame) {
        wrap = wrap.child(form);
    }
    if let Some(toolbar) = toolbar::render(&frame) {
        wrap = wrap.child(toolbar);
    }
    if let Some(indicators) = toolbar::indicators(&frame) {
        wrap = wrap.child(indicators);
    }
    if let Some(bar) = action_bar::render(&frame, ActionBarPosition::Top) {
        wrap = wrap.child(bar);
    }
    wrap = wrap.child(scroll_region(&frame));
    if let Some(bar) = action_bar::render(&frame, ActionBarPosition::Bottom) {
        wrap = wrap.child(bar);
    }
    if let Some(pagination) = pagination::render(&frame) {
        wrap = wrap.child(pagination);
    }
    wrap.to_html()
        .with_assets(&table.assets)
        .style(table_view_style())
}

/// 横向滚动与固定表头都在这个区域里发生。能横向滚动时 Alpine 按滚动位置标出两侧阴影，
/// 固定列只有在确实被内容压住的那一侧才显示阴影。
fn scroll_region(frame: &Frame<'_>) -> Html {
    let view = &frame.table.view;
    let label = frame
        .table
        .caption
        .as_ref()
        .map_or_else(|| "Table".to_owned(), |caption| caption.get(&frame.ctx));
    let mut region = HtmlDiv::new()
        .class("kxed-table-scroll")
        .role("region")
        .aria("label", label)
        .tabindex(0);
    let height = view.max_height.as_deref().and_then(css_length);
    if let Some(height) = height {
        region = region.attr("style", format!("max-height:{height}"));
    }
    let horizontal = view.min_width.is_some() || frame.has_fixed();
    if horizontal || height.is_some() {
        region = region.data("overflow", "auto");
    }
    if horizontal {
        region = region
            .attr("x-data", SHADOW_STATE)
            .attr("x-init", "sync($el)")
            .attr("x-on:scroll.passive", "sync($el)")
            .attr("x-on:resize.window", "sync($el)")
            .attr("x-bind:data-shadow-start", "start")
            .attr("x-bind:data-shadow-end", "end");
    }
    region.child(table_element(frame)).to_html()
}

/// RTL 下 scrollLeft 为负，取绝对值后两个方向的判定一致。
const SHADOW_STATE: &str = "{start:false,end:false,sync(el){const left=Math.abs(el.scrollLeft);this.start=left>0;this.end=left+el.clientWidth<el.scrollWidth-1}}";

/// 这一次渲染要出现哪些列：先看列自己的 `visible`，再看列显隐开关，最后按列设置的顺序排列，
/// 起始侧固定列排到最前、末尾侧固定列排到最后。`visible` 的求值上下文是表级而不是行级。
fn visible_columns<'a>(table: &'a Table, ctx: &ClosureCtx<'_>) -> Vec<&'a dyn TableColumn> {
    let mut columns: Vec<&'a dyn TableColumn> = table
        .columns
        .iter()
        .map(|column| &**column)
        .filter(|column: &&dyn TableColumn| {
            let chrome = column.column();
            chrome.visible.get(ctx) && toggled_on(table, chrome)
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
    }
    columns.sort_by_key(|column| match column.column().fixed {
        Some(ColumnFixed::Start) => 0,
        None => 1,
        Some(ColumnFixed::End) => 2,
    });
    columns
}

pub(super) fn toggled_on(table: &Table, column: &Column) -> bool {
    !column.toggleable
        || table
            .state
            .query()
            .column_visible(&column.name, column.toggled_hidden)
}

/// 拖放的落点只有在 drop 那一刻才知道，而 `data-livecell-params` 是渲染期写死的。
/// 这颗隐藏按钮让 Alpine 先改写参数再触发点击，重排因此复用同一条 delegated click 通道。
fn reorder_commit(frame: &Frame<'_>) -> Html {
    HtmlButton::new()
        .r#type("button")
        .hidden(true)
        .tabindex(-1)
        .aria("hidden", "true")
        .attr("x-ref", "kxedReorder")
        .data("livecell-click", frame.state.reorder_action())
        .data("livecell-params", "[]")
        .to_html()
}

fn table_element(frame: &Frame<'_>) -> Html {
    let mut element = HtmlTable::new().class(ElementKind::TABLE.default_classes());
    let density = frame.density();
    if density != TableDensity::Default {
        element = element.data("density", density.as_str());
    }
    if frame.table.view.max_height.is_some() {
        element = element.data("sticky-head", "");
    }
    if let Some(width) = frame.table.view.min_width.as_deref().and_then(css_length) {
        element = element.attr("style", format!("min-width:{width}"));
    }
    if let Some(caption) = &frame.table.caption {
        element = element.child(
            HtmlCaption::new()
                .child(Html::text(&caption.get(&frame.ctx)))
                .to_html(),
        );
    }
    element = element
        .child(head::render(frame))
        .child(body::render(frame));
    if let Some(footer) = summary::footer(frame) {
        element = element.child(footer);
    }
    element.to_html()
}
