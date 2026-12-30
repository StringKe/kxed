//! 统计数字的取值与格式化：文本、带精度与千分位的数字，以及趋势方向。数字在服务端按固定规则写成文本，不依赖浏览器的 locale，同一取值在各处显示一致。

use crate::sdui::display::{format_number, viewer_locale_text};
use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure};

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
            (Self::Flat, _) => Color::Gray,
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

/// 数字格式：小数位数、千分位分隔符与金额符号。金额符号写进数值文本本身，与 `NumberColumn::currency`、`NumberEntry::currency` 产出同一个字符串，负号在符号前。
#[derive(Clone)]
pub(super) struct NumberFormat {
    pub precision: Option<u8>,
    pub group_separator: String,
    pub decimal_separator: String,
    pub currency: Option<Closure<String>>,
    pub viewer_locale: bool,
}

impl Default for NumberFormat {
    fn default() -> Self {
        Self {
            precision: None,
            group_separator: ",".to_string(),
            decimal_separator: ".".to_string(),
            currency: None,
            viewer_locale: false,
        }
    }
}

impl NumberFormat {
    pub fn format(&self, value: f64, ctx: &ClosureCtx<'_>) -> String {
        if self.viewer_locale {
            let currency = self.currency.as_ref().map(|symbol| symbol.get(ctx));
            return viewer_locale_text(ctx.locale(), value, self.precision, currency.as_deref());
        }
        let mut text = format_number(
            value,
            self.precision,
            &self.group_separator,
            &self.decimal_separator,
        );
        if let Some(symbol) = &self.currency {
            text = crate::sdui::display::currency_text(&text, &symbol.get(ctx));
        }
        text
    }
}

/// `Stat::number` 的取值：浮点与各宽度整数都直接传入，统一按 f64 格式化，绝对值超过 2^53 的整数会丢精度。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatNumber(pub(super) f64);

impl From<f64> for StatNumber {
    fn from(value: f64) -> Self {
        Self(value)
    }
}

macro_rules! stat_number_from {
    ($($number:ty),*) => {$(
        impl From<$number> for StatNumber {
            fn from(value: $number) -> Self {
                Self(value as f64)
            }
        }
    )*};
}

stat_number_from!(f32, i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

/// 统计块的取值来源。倒计时只下发截止时间，剩余时间由浏览器按本机时钟逐秒计算。
pub(super) enum StatValue {
    Text(Closure<String>),
    Amounts(Closure<Vec<String>>),
    Number(f64),
    Countdown(super::countdown::Countdown),
}

impl StatValue {
    pub fn text(value: impl IntoClosure<String>) -> Self {
        Self::Text(value.into_closure())
    }
}
