//! 数值列：数量与金额。默认右对齐并用等宽数字，千分位与小数位在服务端由 `format_number` 写成文本，不依赖浏览器 locale；货币符号或代码作为前缀，计量单位放进表头。

use super::builders::{column_builders, column_link_builders};
use super::chrome::{Column, ColumnAlign};
use super::decorate::column_style;
use super::prepared::PreparedColumn;
use super::TableColumn;
use crate::sdui::display::{number_format_builders, NumberFormat};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::value::cell_text;
use crate::sdui::{Assets, RenderSink};
use serde_json::Value;
use std::sync::{Arc, RwLock};

/// 共享数值格式配置：让 `summarize()` 无论在格式 builder 之前还是之后调用，都继承最终的千分位、小数位与币种。
#[derive(Default)]
struct SharedNumberFormat(Arc<RwLock<NumberFormat>>);

impl SharedNumberFormat {
    fn set_precision(&mut self, precision: u8) {
        self.0
            .write()
            .expect("number format lock")
            .set_precision(precision);
    }

    fn set_group_separator(&mut self, separator: impl Into<String>) {
        self.0
            .write()
            .expect("number format lock")
            .set_group_separator(separator);
    }

    fn set_decimal_separator(&mut self, separator: impl Into<String>) {
        self.0
            .write()
            .expect("number format lock")
            .set_decimal_separator(separator);
    }

    fn set_currency(&mut self, symbol: impl IntoClosure<String>) {
        self.0
            .write()
            .expect("number format lock")
            .set_currency(symbol);
    }

    fn enable_viewer_locale(&mut self) {
        self.0
            .write()
            .expect("number format lock")
            .enable_viewer_locale();
    }

    fn format(&self, ctx: &ClosureCtx<'_>, value: f64) -> String {
        self.0
            .read()
            .expect("number format lock")
            .format(ctx, value)
    }
}

/// 数值列。取值不是有限数时退回原文，空值走列的 placeholder。
pub struct NumberColumn {
    column: Column,
    format: SharedNumberFormat,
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
            format: SharedNumberFormat::default(),
        }
    }

    /// 在汇总行里显示本列的汇总值，继承当前列的千分位、小数位、币种与本地化数值格式。
    pub fn summarize(mut self) -> Self {
        let name = self.column.name.clone();
        let format = Arc::clone(&self.format.0);
        self.column.summary = Some(Closure::new(move |ctx| {
            let value = ctx.get(&name);
            match parse_summary_number(value) {
                Some(number) => format
                    .read()
                    .expect("number format lock")
                    .format(ctx, number),
                None => cell_text(value),
            }
        }));
        self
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

fn parse_summary_number(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok(),
        Value::Bool(flag) => Some(if *flag { 1.0 } else { 0.0 }),
        _ => None,
    }
    .filter(|number| number.is_finite())
}

number_format_builders!(NumberColumn, viewer_locale);

impl TableColumn for NumberColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let Some(value) = cell.number() else {
            if cell.render_empty_link(&cell.state(), sink) {
                return;
            }
            cell.decorated(cell.display_text(), sink);
            return;
        };
        let text = self.format.format(cell.ctx(), value);
        cell.decorated(cell.decorated_text(&text), sink);
    }
}

column_builders!(NumberColumn, custom_summarize);
column_link_builders!(NumberColumn);

#[cfg(test)]
mod tests {
    use super::NumberColumn;
    use crate::sdui::table::column::TableColumn;
    use crate::sdui::ClosureCtx;
    use serde_json::json;

    #[test]
    fn summarize_inherits_number_format_regardless_of_call_order() {
        let totals = json!({"amount": 12345.6, "count": 9876, "note": "N/A"});
        let base = ClosureCtx::empty();
        let ctx = base.for_record(&totals);

        let before = NumberColumn::make("amount").currency("¥").summarize();
        let after = NumberColumn::make("amount").summarize().currency("¥");
        let prec = NumberColumn::make("count").precision(2).summarize();
        let raw = NumberColumn::make("note").currency("¥").summarize();

        assert_eq!(
            before.column().summary.as_ref().unwrap().get(&ctx),
            "¥12,345.60"
        );
        assert_eq!(
            after.column().summary.as_ref().unwrap().get(&ctx),
            "¥12,345.60"
        );
        assert_eq!(
            prec.column().summary.as_ref().unwrap().get(&ctx),
            "9,876.00"
        );
        assert_eq!(raw.column().summary.as_ref().unwrap().get(&ctx), "N/A");
    }
}
