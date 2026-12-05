//! 数值列：数量与金额。默认右对齐并用等宽数字，千分位与小数位在服务端由 `format_number` 写成文本，不依赖浏览器 locale；货币符号或代码作为前缀，计量单位放进表头。

use super::builders::{column_builders, column_link_builders};
use super::chrome::{Column, ColumnAlign};
use super::decorate::column_style;
use super::prepared::PreparedColumn;
use super::TableColumn;
use crate::sdui::display::{number_format_builders, NumberFormat};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::value::cell_text;
use crate::sdui::{Assets, Html};

/// 数值列。取值不是有限数时退回原文，空值走列的 placeholder。
pub struct NumberColumn {
    column: Column,
    format: NumberFormat,
}

impl NumberColumn {
    pub fn make(name: impl Into<String>) -> Self {
        let mut column = Column::new(name, ElementKind::TABLE_CELL);
        column.align = ColumnAlign::End;
        column
            .extra_classes
            .push(Closure::value("kxed-table-number".to_string()));
        column.assets = Assets::default().styles([column_style()]);
        Self {
            column,
            format: NumberFormat::default(),
        }
    }

    /// 从同行记录读取币种字段（如 `BRL`/`INR`/`USD`）并拼在千分位金额前，适配多币种对账表。
    pub fn currency_field(self, field_name: impl Into<String>) -> Self {
        let field = field_name.into();
        self.currency(move |ctx: &ClosureCtx<'_>| {
            let raw = cell_text(ctx.get(&field));
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return String::new();
            }
            if trimmed.bytes().all(|byte| byte.is_ascii_alphabetic()) {
                format!("{trimmed} ")
            } else {
                trimmed.to_string()
            }
        })
    }
}

number_format_builders!(NumberColumn, viewer_locale);

impl TableColumn for NumberColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>) -> Html {
        let Some(value) = cell.number() else {
            return cell.decorated(Html::text(&cell.display_text()));
        };
        let text = self.format.format(cell.ctx(), value);
        cell.decorated(Html::text(&cell.decorated_text(&text)))
    }
}

column_builders!(NumberColumn);
column_link_builders!(NumberColumn);
