//! 表格渲染：工具条、表格本体与分页条。渲染是同步的，取数只发生在 mount 与 event，
//! 这里只把已经取回的一页记录写成 HTML。

mod body;
mod head;
mod pagination;

use super::column::TableColumn;
use super::component::Table;
use super::state::TableState;
use super::url::KEY_SEARCH;
use crate::schema::{ClosureCtx, ElementKind, SchemaSource};
use crate::{Html, HtmlCaption, HtmlDiv, HtmlInput, HtmlTable, ToHtml};
use serde_json::json;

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
        let extra = u32::from(self.table.selectable) + u32::from(self.table.row_actions.is_some());
        u32::try_from(self.columns.len())
            .unwrap_or(u32::MAX)
            .saturating_add(extra)
    }
}

pub(super) fn render(table: &Table, ctx: &ClosureCtx<'_>) -> Html {
    let frame = Frame {
        table,
        state: &table.state,
        ctx: *ctx,
        columns: table
            .columns
            .iter()
            .map(|column| &**column)
            .filter(|column: &&dyn TableColumn| column.column().visible.get(ctx))
            .collect(),
        selected: table.state.selected(ctx),
        field_root: table.state.field_root(),
    };
    let mut wrap = HtmlDiv::new()
        .class(ElementKind::TABLE_WRAP.default_classes())
        .data("livewire-key", format!("table:{}", frame.state.table()));
    if table.selectable {
        // 行选择按最近的 data-livewire-field 收集 array 形状，选中框分散在各行，
        // 承载它的元素必须包住整张表。
        wrap = wrap.data("livewire-field", frame.state.selected_path());
    }
    if let Some(toolbar) = toolbar(&frame) {
        wrap = wrap.child(toolbar);
    }
    wrap = wrap.child(table_element(&frame));
    if let Some(pagination) = pagination::render(&frame) {
        wrap = wrap.child(pagination);
    }
    wrap.to_html().with_assets(&table.assets)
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
    element
        .child(head::render(frame))
        .child(body::render(frame))
        .to_html()
}

fn toolbar(frame: &Frame<'_>) -> Option<Html> {
    let table = frame.table;
    let mut children = Vec::new();
    if table.searchable {
        children.push(search(frame));
    }
    if let Some(source) = &table.toolbar {
        children.push(source.get(&frame.ctx).render(&frame.ctx));
    }
    if let (Some(source), false) = (&table.bulk_actions, frame.selected.is_empty()) {
        children.push(bulk_actions(frame, source));
    }
    if children.is_empty() {
        return None;
    }
    Some(
        HtmlDiv::new()
            .class(ElementKind::TABLE_TOOLBAR.default_classes())
            .children(children)
            .to_html(),
    )
}

/// 搜索框的值取自查询而不是 store：查询是从 URL 重建的那一份，
/// 让 store 决定显示什么会在重挂后显示一个并未生效的搜索词。
fn search(frame: &Frame<'_>) -> Html {
    HtmlInput::new()
        .class(ElementKind::TABLE_SEARCH.default_classes())
        .r#type("search")
        .value(frame.state.query().search())
        .placeholder(frame.table.search_placeholder.get(&frame.ctx))
        .aria("label", frame.table.search_placeholder.get(&frame.ctx))
        .data("livewire-model", frame.state.field_target(KEY_SEARCH))
        .data("livewire-events", "input")
        .data("livewire-debounce", frame.table.search_debounce.to_string())
        .to_html()
}

/// 批量动作的求值根是一条合成记录 `{"selected": [...], "count": n}`，
/// 按钮因此能用普通闭包把当前选中的 key 写进自己的参数。
fn bulk_actions(frame: &Frame<'_>, source: &SchemaSource) -> Html {
    let selection = json!({"selected": frame.selected, "count": frame.selected.len()});
    let ctx = frame.ctx.for_record(&selection);
    HtmlDiv::new()
        .class(ElementKind::TABLE_ROW_ACTIONS.default_classes())
        .child(source.get(&ctx).render(&ctx))
        .to_html()
}
