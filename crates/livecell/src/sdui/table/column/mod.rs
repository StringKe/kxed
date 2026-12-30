//! 列：列类型、对齐、取值、单元格内容装饰与单元格渲染。列不复用 `Field`，因为字段 chrome 是纵向表单外壳，而列的 label 属于 `<th>` 且每列只出现一次，硬套会产出错误的 DOM。

mod action_binding;
mod action_select;
mod action_toggle;
mod badge;
mod boolean;
#[cfg(test)]
mod boolean_tests;
mod builders;
mod chrome;
mod date;
#[cfg(test)]
mod date_tests;
mod decorate;
mod display;
mod editable;
mod group;
mod length;
mod measure;
mod money;
mod multi_money;
mod number;
mod prepared;
mod record_link;
mod tag_list;
#[cfg(test)]
mod tests;

pub use crate::sdui::value::cell_text;
pub(crate) use action_binding::push_unique_action;
pub use action_binding::{BoundRowAction, RowActionBindings};
pub use action_select::ActionSelectColumn;
pub use action_toggle::ActionToggleColumn;
pub use badge::BadgeColumn;
pub use boolean::BooleanColumn;
#[cfg(feature = "fly")]
pub(crate) use boolean::{render_bool_badge, render_empty_cell};
pub use builders::{
    column_builders, column_common_builders, column_edit_builders, column_link_builders,
    column_text_builders,
};
pub use chrome::{
    Column, ColumnAlign, ColumnFixed, EDIT_SEGMENT, escape_segment, unescape_segment,
};
pub use date::DateColumn;
pub use decorate::column_style;
pub use display::{ColorColumn, IconColumn, ImageColumn, TextColumn};
pub use editable::{
    CheckboxColumn, ColumnEdit, ColumnOption, NumberInputColumn, SelectColumn, TextInputColumn,
    ToggleColumn,
};
pub use group::ColumnGroup;
pub(crate) use group::ColumnGroupMeta;
pub(crate) use length::css_length;
pub use measure::{ProgressColumn, RatingColumn};
pub use money::MoneyColumn;
pub use multi_money::MultiMoneyColumn;
pub use number::NumberColumn;
pub use prepared::PreparedColumn;
pub use record_link::RecordLink;
pub use tag_list::TagListColumn;

use crate::sdui::RenderSink;
use serde_json::Value;

/// [`TableColumn::export_text`] 返回的改写器。
pub(crate) type ExportText = Box<dyn Fn(&Value, Option<&Value>) -> Option<String> + Send + Sync>;

/// 一列的合同：交出 chrome 供表头与单元格外壳使用，再按行渲染单元格内容。
/// 第三方列实现它就能与内置列混排，主题槽位用 `ElementKind::new` 自行声明，链式 builder 用 `column_builders!` 生成，单元格内容经 `PreparedColumn::decorated` 出。
pub trait TableColumn: Send + Sync + 'static {
    fn column(&self) -> &Column;

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>);

    /// 行内编辑的服务端复核。默认拒绝：只读列不能因为客户端伪造一条编辑路径就被改写。
    fn accepts_edit(&self, _cell: &PreparedColumn<'_>, _value: &Value) -> bool {
        false
    }

    /// 这一列是缩略图，列表跳转占位据此带缩略图列。
    fn shows_thumbnail(&self) -> bool {
        false
    }

    /// 导出时区语义元数据：区分 `Instant`（服务端按时区格式化）与 `CalendarDate`（纯 `YYYY-MM-DD` 不换算）。
    fn temporal_kind(&self) -> Option<crate::sdui::temporal::TemporalColumnKind> {
        None
    }

    /// 取值到界面叫法的对照，导出据此写出与列表相同的文字；没有列出的取值按原值导出。
    fn state_labels(&self, _ctx: &crate::sdui::ClosureCtx<'_>) -> Vec<(String, String)> {
        Vec::new()
    }

    /// 取值在 `state_labels` 里的查找键，认多种写法的列在这里归一。
    fn state_key(&self) -> fn(Option<&Value>) -> String {
        cell_text
    }

    /// 导出时改写本列取值，参数是整行记录与本列取值；没有改写器或它返回 `None` 时按原值导出。
    fn export_text(&self) -> Option<ExportText> {
        None
    }

    /// 行内编辑关联的动作名。
    fn inline_action(&self) -> Option<&str> {
        None
    }

    /// 行内编辑关联的 procedure 名，供页面能力探测收集。
    fn inline_procedure(&self) -> Option<&'static str> {
        None
    }

    /// 本列接管的行内动作名列表，供上层折叠末尾重复操作按钮。
    fn claimed_actions(&self) -> Vec<String> {
        Vec::new()
    }
}

impl TableColumn for Box<dyn TableColumn> {
    fn column(&self) -> &Column {
        (**self).column()
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        (**self).cell(cell, sink)
    }

    fn accepts_edit(&self, cell: &PreparedColumn<'_>, value: &Value) -> bool {
        (**self).accepts_edit(cell, value)
    }

    fn shows_thumbnail(&self) -> bool {
        (**self).shows_thumbnail()
    }

    fn temporal_kind(&self) -> Option<crate::sdui::temporal::TemporalColumnKind> {
        (**self).temporal_kind()
    }

    fn state_labels(&self, ctx: &crate::sdui::ClosureCtx<'_>) -> Vec<(String, String)> {
        (**self).state_labels(ctx)
    }

    fn state_key(&self) -> fn(Option<&Value>) -> String {
        (**self).state_key()
    }

    fn export_text(&self) -> Option<ExportText> {
        (**self).export_text()
    }

    fn inline_action(&self) -> Option<&str> {
        (**self).inline_action()
    }

    fn inline_procedure(&self) -> Option<&'static str> {
        (**self).inline_procedure()
    }

    fn claimed_actions(&self) -> Vec<String> {
        (**self).claimed_actions()
    }
}

/// 异构表格列集合宏，免去手动装箱与类型擦除样板。
#[macro_export]
macro_rules! columns {
    () => {
        ::std::vec::Vec::<::std::boxed::Box<dyn $crate::sdui::TableColumn>>::new()
    };
    ($($col:expr),+ $(,)?) => {
        ::std::vec![$(::std::boxed::Box::new($col) as ::std::boxed::Box<dyn $crate::sdui::TableColumn>),+]
    };
}
