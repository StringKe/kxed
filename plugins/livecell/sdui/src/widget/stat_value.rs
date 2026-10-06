//! 统计数字的取值与格式化：文本、带精度与千分位的数字，以及趋势方向。
//! 数字在服务端按固定规则写成文本，不依赖浏览器的 locale，同一取值在各处显示一致。

use crate::schema::{Closure, ClosureCtx, Color, IntoClosure};

/// 趋势方向。颜色默认按「上升是好事」映射，`Stat::trend_inverse` 用于成本、延迟这类反向指标。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatTrend {
    Up,
    Down,
    Flat,
}

impl StatTrend {
    pub(super) const fn class(self) -> &'static str {
        match self {
            Self::Up => "kxed-stat-trend-up",
            Self::Down => "kxed-stat-trend-down",
            Self::Flat => "kxed-stat-trend-flat",
        }
    }

    pub(super) const fn color(self, inverse: bool) -> Color {
        match (self, inverse) {
            (Self::Up, false) | (Self::Down, true) => Color::Success,
            (Self::Down, false) | (Self::Up, true) => Color::Danger,
            (Self::Flat, _) => Color::Default,
        }
    }

    /// 方向由 CSS 画成三角，读屏软件读这段文字。
    pub(super) fn default_label(self, ctx: &ClosureCtx<'_>) -> String {
        ctx.sdui(match self {
            Self::Up => "sdui-stat-trend-up",
            Self::Down => "sdui-stat-trend-down",
            Self::Flat => "sdui-stat-trend-flat",
        })
    }
}

impl<F> IntoClosure<StatTrend> for F
where
    F: Fn(&ClosureCtx<'_>) -> StatTrend + Send + Sync + 'static,
{
    fn into_closure(self) -> Closure<StatTrend> {
        Closure::new(self)
    }
}

/// 数字格式：小数位数与千分位分隔符。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NumberFormat {
    pub precision: Option<u8>,
    pub group_separator: String,
    pub decimal_separator: String,
}

impl Default for NumberFormat {
    fn default() -> Self {
        Self {
            precision: None,
            group_separator: ",".to_string(),
            decimal_separator: ".".to_string(),
        }
    }
}

impl NumberFormat {
    /// 非有限数没有可信的展示形态，写成占位横线，不把 `NaN` 与 `inf` 交给用户。
    pub fn format(&self, value: f64) -> String {
        if !value.is_finite() {
            return "-".to_string();
        }
        let raw = match self.precision {
            Some(precision) => format!("{:.*}", usize::from(precision), value),
            None => value.to_string(),
        };
        let (sign, digits) = match raw.strip_prefix('-') {
            Some(rest) => ("-", rest),
            None => ("", raw.as_str()),
        };
        let (integer, fraction) = match digits.split_once('.') {
            Some((integer, fraction)) => (integer, Some(fraction)),
            None => (digits, None),
        };
        let mut text = format!("{sign}{}", self.group(integer));
        if let Some(fraction) = fraction {
            text.push_str(&self.decimal_separator);
            text.push_str(fraction);
        }
        text
    }

    fn group(&self, integer: &str) -> String {
        if self.group_separator.is_empty() {
            return integer.to_string();
        }
        let digits: Vec<char> = integer.chars().collect();
        let mut grouped = String::with_capacity(integer.len() + integer.len() / 3);
        for (index, digit) in digits.iter().enumerate() {
            if index > 0 && (digits.len() - index).is_multiple_of(3) {
                grouped.push_str(&self.group_separator);
            }
            grouped.push(*digit);
        }
        grouped
    }
}

/// 统计块的取值来源。倒计时只下发截止时间，剩余时间由浏览器按本机时钟逐秒计算。
pub(super) enum StatValue {
    Text(Closure<String>),
    Number(f64),
    Countdown(super::countdown::Countdown),
}

impl StatValue {
    pub fn text(value: impl IntoClosure<String>) -> Self {
        Self::Text(value.into_closure())
    }
}
