//! 标题列的选取，以及整行入口与列声明是否冲突的调试期检查。

use super::Frame;
use crate::sdui::schema::ClosureCtx;
use crate::sdui::table::column::{Column, PreparedColumn, TableColumn};
use crate::sdui::table::component::Table;
use crate::sdui::table::records::Record;

/// 标题列在可见列里的位置，整行链接与窄屏卡片标题都落在它上面；窄屏收起的列不算。
pub(super) fn title_position(
    table: &Table,
    columns: &[&dyn TableColumn],
    row_entry: bool,
) -> Option<usize> {
    let shown = |found: &dyn Fn(&Column) -> bool| {
        columns.iter().position(|column| {
            let chrome = column.column();
            !chrome.narrow_hidden && found(chrome)
        })
    };
    if !row_entry {
        return shown(&|column| column.record_title).or_else(|| shown(&|_| true));
    }
    // 主列被列设置或标签页收起后改落到能承载链接的列，否则整行失去唯一入口。
    table
        .main_column()
        .and_then(|main| shown(&|column| std::ptr::eq(column, main)))
        .or_else(|| shown(&|column| column.record_link && column.url.is_none()))
        .or_else(|| shown(&|column| column.record_link))
        .or_else(|| shown(&|_| true))
}

/// 这一行有整行入口时核对列声明：得有一列承载链接，承载它的主列不能另有去处。只在调试构建里调用。
pub(super) fn assert_row_entry(frame: &Frame<'_>, ctx: &ClosureCtx<'_>, record: &Record) {
    let table = frame.state.table();
    let main = frame.table.main_column();
    assert!(
        main.is_some() || frame.table.columns.is_empty(),
        "表格 {table} 声明了整行入口（record_url 或 record_action），但没有一列能承载它的链接，整行点不动：\
         每一列都是可编辑列、动作列、快捷筛选列，或写了 without_record_link、hidden_on_narrow。\
         加一列只读的名称列，或去掉整行入口"
    );
    let Some(main) = main else {
        return;
    };
    let shown = frame
        .stack_title()
        .is_some_and(|position| std::ptr::eq(frame.columns[position].column(), main));
    let own = PreparedColumn::new(main, *ctx, record, &frame.field_root).column_link();
    assert!(
        !shown || own.is_none(),
        "表格 {table} 的主列 {} 写了 .url()，盖住了整行入口（record_url 或 record_action），整行点不动：\
         去掉这一列的 .url()，或给代表这一行的另一列加 .record_title()",
        main.name
    );
}
