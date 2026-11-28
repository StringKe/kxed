//! 时长文本的解析与格式化，读写同一种写法。

#[cfg(test)]
mod tests;
use std::fmt;
use std::time::Duration;

const MONTH_SECONDS: u64 = 2_630_016;
const YEAR_SECONDS: u64 = 31_557_600;

/// 时长文本解析失败的原因。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// 输入为空或仅含空白。
    Empty,
    /// 指定字节偏移处缺少数字。
    NumberExpected(usize),
    /// 指定字节偏移处存在非法字符。
    InvalidCharacter(usize),
    /// 未知的时间单位。
    UnknownUnit(String),
    /// 数值溢出 `Duration` 可表示范围。
    NumberOverflow,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("the value is empty"),
            Self::NumberExpected(at) => write!(f, "a number is expected at byte {at}"),
            Self::InvalidCharacter(at) => write!(f, "invalid character at byte {at}"),
            Self::UnknownUnit(unit) => {
                write!(
                    f,
                    "unknown unit `{unit}`: use ns, us, ms, s, m, h, d, w, M or y"
                )
            }
            Self::NumberOverflow => f.write_str("the number does not fit in a duration"),
        }
    }
}

impl std::error::Error for Error {}

/// 拼接多个 `<数字><单位>` 片段，片段之间可以有空白，`1h 30m` 与 `1h30m` 相同。
pub fn parse_duration(text: &str) -> Result<Duration, Error> {
    if text == "0" {
        return Ok(Duration::ZERO);
    }
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut cursor = Cursor {
        chars: &chars,
        at: 0,
    };
    let mut total = Duration::ZERO;
    loop {
        cursor.skip_space();
        if cursor.done() {
            break;
        }
        let value = cursor.number()?;
        let fraction = cursor.fraction()?;
        let unit = cursor.unit()?;
        add(&mut total, unit.scaled(value, fraction)?)?;
    }
    if total.is_zero() && chars.iter().all(|(_, c)| c.is_whitespace()) {
        return Err(Error::Empty);
    }
    Ok(total)
}

struct Cursor<'a> {
    chars: &'a [(usize, char)],
    at: usize,
}

impl Cursor<'_> {
    fn done(&self) -> bool {
        self.at == self.chars.len()
    }

    fn offset(&self) -> usize {
        self.chars.get(self.at).map_or_else(
            || self.chars.last().map_or(0, |(at, c)| at + c.len_utf8()),
            |(at, _)| *at,
        )
    }

    fn skip_space(&mut self) {
        while !self.done() && self.chars[self.at].1.is_whitespace() {
            self.at += 1;
        }
    }

    fn number(&mut self) -> Result<u64, Error> {
        let start = self.at;
        let mut value: u64 = 0;
        while !self.done() && self.chars[self.at].1.is_ascii_digit() {
            value = value
                .checked_mul(10)
                .and_then(|value| value.checked_add(self.chars[self.at].1 as u64 - '0' as u64))
                .ok_or(Error::NumberOverflow)?;
            self.at += 1;
        }
        if self.at == start {
            return Err(Error::NumberExpected(self.offset()));
        }
        Ok(value)
    }

    fn fraction(&mut self) -> Result<Option<(u64, u64)>, Error> {
        if self.done() || self.chars[self.at].1 != '.' {
            return Ok(None);
        }
        self.at += 1;
        let start = self.at;
        let mut numerator: u64 = 0;
        let mut denominator: u64 = 1;
        while !self.done() && self.chars[self.at].1.is_ascii_digit() {
            numerator = numerator
                .checked_mul(10)
                .and_then(|value| value.checked_add(self.chars[self.at].1 as u64 - '0' as u64))
                .ok_or(Error::NumberOverflow)?;
            denominator = denominator.checked_mul(10).ok_or(Error::NumberOverflow)?;
            self.at += 1;
        }
        if self.at == start {
            return Err(Error::InvalidCharacter(self.offset()));
        }
        Ok(Some((numerator, denominator)))
    }

    fn unit(&mut self) -> Result<Unit, Error> {
        let start = self.at;
        while !self.done() {
            let c = self.chars[self.at].1;
            if c.is_ascii_alphabetic() || c == 'µ' {
                self.at += 1;
            } else {
                break;
            }
        }
        let text: String = self.chars[start..self.at].iter().map(|(_, c)| *c).collect();
        Unit::parse(&text).ok_or(Error::UnknownUnit(text))
    }
}

#[derive(Clone, Copy)]
enum Unit {
    Nanosecond,
    Microsecond,
    Millisecond,
    Second,
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Year,
}

impl Unit {
    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "nanos" | "nsec" | "ns" => Self::Nanosecond,
            "usec" | "us" | "µs" => Self::Microsecond,
            "millis" | "msec" | "ms" => Self::Millisecond,
            "seconds" | "second" | "secs" | "sec" | "s" => Self::Second,
            "minutes" | "minute" | "min" | "mins" | "m" => Self::Minute,
            "hours" | "hour" | "hr" | "hrs" | "h" => Self::Hour,
            "days" | "day" | "d" => Self::Day,
            "weeks" | "week" | "wk" | "wks" | "w" => Self::Week,
            "months" | "month" | "M" => Self::Month,
            "years" | "year" | "yr" | "yrs" | "y" => Self::Year,
            _ => return None,
        })
    }

    fn scaled(self, value: u64, fraction: Option<(u64, u64)>) -> Result<Duration, Error> {
        let nanos_per_unit = match self {
            Self::Nanosecond => 1,
            Self::Microsecond => 1_000,
            Self::Millisecond => 1_000_000,
            Self::Second => 1_000_000_000,
            Self::Minute => 60 * 1_000_000_000,
            Self::Hour => 3_600 * 1_000_000_000,
            Self::Day => 86_400 * 1_000_000_000,
            Self::Week => 604_800 * 1_000_000_000,
            Self::Month => MONTH_SECONDS as u128 * 1_000_000_000,
            Self::Year => YEAR_SECONDS as u128 * 1_000_000_000,
        };
        let mut total = u128::from(value) * nanos_per_unit;
        if let Some((numerator, denominator)) = fraction {
            total += self.fractional(numerator, denominator)?;
        }
        let seconds = u64::try_from(total / 1_000_000_000).map_err(|_| Error::NumberOverflow)?;
        Ok(Duration::new(seconds, (total % 1_000_000_000) as u32))
    }

    /// 小数部分换算成纳秒；单位本身小于纳秒或结果超出 `u128` 时拒绝。
    fn fractional(self, numerator: u64, denominator: u64) -> Result<u128, Error> {
        let nanos_per_unit: u128 = match self {
            Self::Nanosecond => return Err(Error::NumberOverflow),
            Self::Microsecond => 1_000,
            Self::Millisecond => 1_000_000,
            Self::Second => 1_000_000_000,
            Self::Minute => 60 * 1_000_000_000,
            Self::Hour => 3_600 * 1_000_000_000,
            Self::Day => 86_400 * 1_000_000_000,
            Self::Week => 604_800 * 1_000_000_000,
            Self::Month => MONTH_SECONDS as u128 * 1_000_000_000,
            Self::Year => YEAR_SECONDS as u128 * 1_000_000_000,
        };
        Ok(u128::from(numerator) * nanos_per_unit / u128::from(denominator))
    }
}

fn add(total: &mut Duration, part: Duration) -> Result<(), Error> {
    *total = total.checked_add(part).ok_or(Error::NumberOverflow)?;
    Ok(())
}
/// 将 `Duration` 格式化为 [`parse_duration`] 可读回的文本（如 `2h 37m`，零时长为 `0s`）。
pub fn format_duration(value: Duration) -> FormattedDuration {
    FormattedDuration(value)
}

/// 实现 `Display` 的人类可读时长包装类型。
pub struct FormattedDuration(Duration);

impl FormattedDuration {
    /// 返回底层 `Duration` 引用。
    pub fn get_ref(&self) -> &Duration {
        &self.0
    }
}

impl fmt::Display for FormattedDuration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let seconds = self.0.as_secs();
        let nanos = self.0.subsec_nanos();
        if seconds == 0 && nanos == 0 {
            return f.write_str("0s");
        }
        let years = seconds / YEAR_SECONDS;
        let rest = seconds % YEAR_SECONDS;
        let months = rest / MONTH_SECONDS;
        let rest = rest % MONTH_SECONDS;
        let days = rest / 86_400;
        let rest = rest % 86_400;
        let mut first = true;
        let mut item = |f: &mut fmt::Formatter<'_>, value: u64, unit: &str, plural: bool| {
            if value == 0 {
                return Ok(());
            }
            if !first {
                f.write_str(" ")?;
            }
            first = false;
            write!(f, "{value}{unit}")?;
            if plural && value > 1 {
                f.write_str("s")?;
            }
            Ok(())
        };
        item(f, years, "year", true)?;
        item(f, months, "month", true)?;
        item(f, days, "day", true)?;
        item(f, rest / 3_600, "h", false)?;
        item(f, rest % 3_600 / 60, "m", false)?;
        item(f, rest % 60, "s", false)?;
        item(f, u64::from(nanos / 1_000_000), "ms", false)?;
        item(f, u64::from(nanos / 1_000 % 1_000), "us", false)?;
        item(f, u64::from(nanos % 1_000), "ns", false)?;
        Ok(())
    }
}
