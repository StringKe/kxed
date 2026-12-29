//! 规则到 HTML 约束属性的映射。同一条声明既进控件属性又进服务端判定，浏览器提示与服务端结论因此不会分叉。`type` 归控件自己所有：同一条规则可能挂在 textarea 或 select 上，改 type 会毁掉控件。

use super::{Rule, RuleKind, number_text};

impl Rule {
    /// 本条规则贡献的控件属性。`required` 不在这里，它由 `requires_value` 单独判定。
    pub fn html_attributes(&self) -> Vec<(&'static str, String)> {
        match &self.kind {
            RuleKind::MinLength(min) => vec![("minlength", min.to_string())],
            RuleKind::MaxLength(max) => vec![("maxlength", max.to_string())],
            RuleKind::MinValue(min) => vec![("min", number_text(*min))],
            RuleKind::MaxValue(max) => vec![("max", number_text(*max))],
            RuleKind::Between(min, max) => {
                vec![("min", number_text(*min)), ("max", number_text(*max))]
            }
            RuleKind::MultipleOf(step) => vec![("step", number_text(*step))],
            RuleKind::Pattern { pattern, .. } => vec![("pattern", pattern.clone())],
            RuleKind::Alpha => vec![("pattern", super::ALPHA_PATTERN.to_string())],
            RuleKind::AlphaNum => vec![("pattern", super::ALPHA_NUM_PATTERN.to_string())],
            RuleKind::AlphaDash => vec![("pattern", super::ALPHA_DASH_PATTERN.to_string())],
            RuleKind::Email => vec![("inputmode", "email".to_string())],
            RuleKind::Url | RuleKind::HttpUrl => vec![("inputmode", "url".to_string())],
            RuleKind::Numeric => vec![("inputmode", "decimal".to_string())],
            RuleKind::Integer => vec![
                ("inputmode", "numeric".to_string()),
                ("step", "1".to_string()),
            ],
            RuleKind::MinorMoneyRange(min, max) => vec![
                ("inputmode", "numeric".to_string()),
                ("step", "1".to_string()),
                ("min", min.to_string()),
                ("max", max.to_string()),
            ],
            _ => Vec::new(),
        }
    }
}
