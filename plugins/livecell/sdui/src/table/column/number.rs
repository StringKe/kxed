//! 数值列：数量与金额。按 Ant 数据格式规范默认右对齐并用等宽数字，千分位与小数位在服务端
//! 由 `format_number` 写成文本，不依赖浏览器 locale；货币符号或代码作为前缀，计量单位放进表头。

use super::builders::{column_builders, column_link_builders};
use super::chrome::{Column, ColumnAlign};
use super::decorate::column_style;
use super::prepared::PreparedColumn;
use super::TableColumn;
use crate::display::{currency_text, format_number, viewer_locale_text, CURRENCY_PRECISION};
use crate::schema::{Closure, ElementKind, IntoClosure};
use crate::{Assets, Html};

/// 数值列。取值不是有限数时退回原文，空值走列的 placeholder。
pub struct NumberColumn {
    column: Column,
    precision: Option<u8>,
    group_separator: String,
    decimal_separator: String,
    currency: Option<Closure<String>>,
    viewer_locale: bool,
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
            precision: None,
            group_separator: ",".to_string(),
            decimal_separator: ".".to_string(),
            currency: None,
            viewer_locale: false,
        }
    }

    /// 固定小数位并四舍五入，同一列的小数点因此纵向对齐。
    pub fn precision(mut self, precision: u8) -> Self {
        self.precision = Some(precision);
        self
    }

    pub fn group_separator(mut self, separator: impl Into<String>) -> Self {
        self.group_separator = separator.into();
        self
    }

    pub fn decimal_separator(mut self, separator: impl Into<String>) -> Self {
        self.decimal_separator = separator.into();
        self
    }

    /// 金额：两位小数加货币符号，例如 `¥`、`CNY ` 或按行取币种的闭包，负号在符号前（`-¥3.00`）；与 `NumberEntry::currency` 同签名。
    pub fn currency(mut self, symbol: impl IntoClosure<String>) -> Self {
        self.precision = Some(CURRENCY_PRECISION);
        self.currency = Some(symbol.into_closure());
        self
    }

    /// 按页面语言格式化：分组与小数点经 `I18n::format_number`，`currency` 给 ISO 4217 代码时经 `I18n::format_currency`；
    /// `group_separator` 与 `decimal_separator` 不再生效。
    pub fn viewer_locale(mut self) -> Self {
        self.viewer_locale = true;
        self
    }
}

impl TableColumn for NumberColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>) -> Html {
        let Some(value) = cell.number() else {
            return cell.decorated(Html::text(&cell.display_text()));
        };
        if self.viewer_locale {
            let currency = self.currency.as_ref().map(|symbol| symbol.get(cell.ctx()));
            let text = viewer_locale_text(
                cell.ctx().locale(),
                value,
                self.precision,
                currency.as_deref(),
            );
            return cell.decorated(Html::text(&cell.decorated_text(&text)));
        }
        let mut text = format_number(
            value,
            self.precision,
            &self.group_separator,
            &self.decimal_separator,
        );
        if let Some(symbol) = &self.currency {
            text = currency_text(&text, &symbol.get(cell.ctx()));
        }
        cell.decorated(Html::text(&cell.decorated_text(&text)))
    }
}

column_builders!(NumberColumn);
column_link_builders!(NumberColumn);
