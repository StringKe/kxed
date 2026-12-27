//! 可编辑列：下拉、开关、文本输入、数字输入与勾选框。控件都绑定在 `$table.<表>.$edit` 命名空间下，编辑值因此与记录分处不同顶层键，store 合并不会把整份记录冲掉。

mod input;
mod select;
mod toggle;

pub use input::{NumberInputColumn, TextInputColumn};
pub use select::{ColumnOption, SelectColumn};
pub use toggle::{CheckboxColumn, ToggleColumn};

use super::chrome::Column;
use super::decorate::column_style;
use super::prepared::PreparedColumn;
use crate::sdui::schema::{Closure, ElementKind};
use crate::sdui::{Assets, AttrBag};
use std::time::Duration;

/// 可编辑列共用的控件状态。
#[derive(Clone)]
pub struct ColumnEdit {
    pub disabled: Closure<bool>,
    pub debounce: Duration,
    pub inline_action: Option<String>,
    pub procedure: Option<&'static str>,
}

impl ColumnEdit {
    /// `debounce` 是控件回传前的静默期：勾选类控件用 `Duration::ZERO` 立即回传，逐字输入的文本框需要一段静默期才不会每敲一下就发一次。
    pub fn new(debounce: Duration) -> Self {
        Self {
            disabled: Closure::value(false),
            debounce,
            inline_action: None,
            procedure: None,
        }
    }

    /// 可编辑列的列外壳：控件不跟随整行点击行为，否则点一下会先跳走而不是进入编辑。
    pub(super) fn column(name: impl Into<String>) -> Column {
        let mut column = Column::new(name, ElementKind::TABLE_CELL);
        column.record_link = false;
        column.assets = Assets::default().styles([column_style()]);
        column
    }

    pub(super) fn attributes(
        &self,
        cell: &PreparedColumn<'_>,
        kind: ElementKind,
        events: &str,
    ) -> AttrBag {
        cell.control(kind, events, self.debounce)
    }

    /// 行级/列级开关与列自身的 `disabled` 任一成立即禁用。
    pub fn is_disabled_in(&self, cell: &PreparedColumn<'_>) -> bool {
        !cell.is_row_editable() || self.disabled.get(cell.ctx())
    }

    /// 控件是否渲染成禁用。比 `is_disabled_in` 多一条「表格有选中行」，它只管呈现，不进 `accepts_edit` 的复核。
    fn renders_disabled_in(&self, cell: &PreparedColumn<'_>) -> bool {
        cell.is_selection_locked() || self.is_disabled_in(cell)
    }
}
