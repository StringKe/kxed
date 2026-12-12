//! 数值 entry：详情里的数量与金额。与 `NumberColumn` 同一套格式化，千分位与小数位由 `format_number` 在服务端写成文本，货币符号或代码写在数字前、负号在符号前，列表与详情因此显示同一个字符串。

use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use super::InfolistEntry;
use crate::sdui::display::{number_format_builders, NumberFormat};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::value::cell_text;
use crate::sdui::RenderSink;
use serde_json::Value;

/// 数值条目。取值是数字或数字字符串时格式化，其余取值退回原文，空值走 placeholder。
pub struct NumberEntry {
    entry: Entry,
    format: NumberFormat,
    prefix: Option<Closure<String>>,
    suffix: Option<Closure<String>>,
}

impl NumberEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
            format: NumberFormat::default(),
            prefix: None,
            suffix: None,
        }
    }

    pub fn prefix(mut self, prefix: impl IntoClosure<String>) -> Self {
        self.prefix = Some(prefix.into_closure());
        self
    }

    /// 计量单位等后缀，例如 ` kg`。
    pub fn suffix(mut self, suffix: impl IntoClosure<String>) -> Self {
        self.suffix = Some(suffix.into_closure());
        self
    }

    /// 从同条记录的指定字段动态读取币种（如 `BRL`/`INR`/`USD`）拼在千分位金额前，默认保留两位小数。
    pub fn currency_field(mut self, field: impl Into<String>) -> Self {
        let field = field.into();
        self.format.set_currency(move |ctx: &ClosureCtx| {
            let code = cell_text(ctx.get(&field));
            let trimmed = code.trim();
            if trimmed.is_empty() {
                String::new()
            } else if trimmed.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
                format!("{trimmed} ")
            } else {
                trimmed.to_string()
            }
        });
        self
    }
}

number_format_builders!(NumberEntry, viewer_locale);

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok(),
        _ => None,
    }
    .filter(|number| number.is_finite())
}

impl InfolistEntry for NumberEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
        let Some(value) = prepared.resolved().as_deref().and_then(number) else {
            prepared.text_or_placeholder(&prepared.state(), sink);
            return;
        };
        let mut text = self.format.format(prepared.ctx(), value);
        if let Some(prefix) = &self.prefix {
            text.insert_str(0, &prefix.get(prepared.ctx()));
        }
        if let Some(suffix) = &self.suffix {
            text.push_str(&suffix.get(prepared.ctx()));
        }
        sink.buf.push_escaped(&text);
    }
}

entry_builders!(NumberEntry);
