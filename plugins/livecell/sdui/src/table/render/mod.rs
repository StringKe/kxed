//! 表格渲染：工具条、表格本体、汇总行与分页条。渲染是同步的，取数只发生在 mount 与 event，
//! 这里只把已经取回的一页记录写成 HTML。

mod body;
mod empty;
mod head;
mod pagination;
mod summary;
mod toolbar;

use super::column::{Column, TableColumn};
use super::component::Table;
use super::state::TableState;
use crate::schema::{ClosureCtx, ElementKind};
use crate::{Html, HtmlButton, HtmlCaption, HtmlDiv, HtmlTable, ToHtml};

/// 一次渲染共享的只读上下文。
pub(super) struct Frame<'a> {
    pub table: &'a Table,
    pub state: &'a TableState,
    pub ctx: ClosureCtx<'a>,
    pub columns: Vec<&'a dyn TableColumn>,
    pub selected: Vec<String>,
    /// 本表在 field store 里的命名空间，行内编辑路径以它为前缀。
    pub field_root: String,
}

impl Frame<'_> {
    /// 表格总列数，空态与错误态的 colspan 用它铺满整行。
    pub fn span(&self) -> u32 {
        u32::try_from(self.columns.len())
            .unwrap_or(u32::MAX)
            .saturating_add(self.leading())
            .saturating_add(u32::from(self.table.rows.actions.is_some()))
    }

    /// 数据列之前还有几列：行选择与拖拽把手各占一列。
    pub fn leading(&self) -> u32 {
        u32::from(self.table.rows.selectable) + u32::from(self.table.rows.reorderable)
    }

    /// 本表是否有任何一列声明了汇总。没有的话连 `<tfoot>` 都不出现。
    pub fn has_summary(&self) -> bool {
        self.columns
            .iter()
            .any(|column| column.column().summary.is_some())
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
    };
    let mut wrap = HtmlDiv::new()
        .class(ElementKind::TABLE_WRAP.default_classes())
        .data("livecell-key", format!("table:{}", frame.state.table()));
    if table.rows.selectable {
        // 行选择按最近的 data-livecell-field 收集 array 形状，选中框分散在各行，
        // 承载它的元素必须包住整张表。
        wrap = wrap.data("livecell-field", frame.state.selected_path());
    }
    if table.rows.reorderable {
        wrap = wrap
            .attr("x-data", "{kxedFrom:null}")
            .child(reorder_commit(&frame));
    }
    if let Some(toolbar) = toolbar::render(&frame) {
        wrap = wrap.child(toolbar);
    }
    if let Some(indicators) = toolbar::indicators(&frame) {
        wrap = wrap.child(indicators);
    }
    let label = table
        .caption
        .as_ref()
        .map_or_else(|| "Table".to_owned(), |caption| caption.get(ctx));
    wrap = wrap.child(
        HtmlDiv::new()
            .class("kxed-table-scroll")
            .role("region")
            .aria("label", label)
            .tabindex(0)
            .child(table_element(&frame)),
    );
    if let Some(pagination) = pagination::render(&frame) {
        wrap = wrap.child(pagination);
    }
    wrap.to_html().with_assets(&table.assets)
}

/// 这一次渲染要出现哪些列：先看列自己的 `visible`，再看列显隐开关。
/// `visible` 的求值上下文是表级而不是行级，一列显示与否整表一致。
fn visible_columns<'a>(table: &'a Table, ctx: &ClosureCtx<'_>) -> Vec<&'a dyn TableColumn> {
    table
        .columns
        .iter()
        .map(|column| &**column)
        .filter(|column: &&dyn TableColumn| {
            let chrome = column.column();
            chrome.visible.get(ctx) && toggled_on(table, chrome)
        })
        .collect()
}

fn toggled_on(table: &Table, column: &Column) -> bool {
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
