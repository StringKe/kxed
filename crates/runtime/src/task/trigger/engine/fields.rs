//! 单个 Cron 字段的解析：`*`、`?`、单值、区间、步进与它们的逗号组合。
//! 位集按下限偏移存放，第 `value - min` 位表示该取值被选中；年份跨 131 个取值，超过单个 `u128`，因此统一用两段位集，其他字段只用第一段。

use super::Error;

const MONTHS: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];
const WEEKDAYS: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];

pub(super) const SECOND_MIN: u32 = 0;
pub(super) const SECOND_MAX: u32 = 59;
pub(super) const MINUTE_MIN: u32 = 0;
pub(super) const MINUTE_MAX: u32 = 59;
pub(super) const HOUR_MIN: u32 = 0;
pub(super) const HOUR_MAX: u32 = 23;
pub(super) const DAY_MIN: u32 = 1;
pub(super) const DAY_MAX: u32 = 31;
pub(super) const MONTH_MIN: u32 = 1;
pub(super) const MONTH_MAX: u32 = 12;
pub(super) const WEEKDAY_MIN: u32 = 1;
pub(super) const WEEKDAY_MAX: u32 = 7;
pub(super) const YEAR_MIN: u32 = 1970;
pub(super) const YEAR_MAX: u32 = 2100;

const WORD_BITS: u32 = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Field {
    pub(super) min: u32,
    bits: [u128; 2],
}

impl Field {
    pub(super) fn parse(text: &str, min: u32, max: u32, names: &[&str]) -> Result<Self, Error> {
        if text.is_empty() {
            return Err(Error::Empty);
        }
        let mut field = Self { min, bits: [0; 2] };
        for item in text.split(',') {
            field.include(item.trim(), max, names)?;
        }
        Ok(field)
    }

    fn include(&mut self, item: &str, max: u32, names: &[&str]) -> Result<(), Error> {
        if item.is_empty() {
            return Err(Error::EmptyItem);
        }
        let min = self.min;
        let (base, step) = match item.split_once('/') {
            Some((base, step)) => (base, Some(number(step, 1, max - min + 1)?)),
            None => (item, None),
        };
        let (start, end) = if base == "*" || base == "?" {
            (min, max)
        } else if let Some((start, end)) = base.split_once('-') {
            let start = value(start, min, max, names)?;
            let end = value(end, min, max, names)?;
            if start > end {
                return Err(Error::ReversedRange(item.to_owned()));
            }
            (start, end)
        } else {
            let start = value(base, min, max, names)?;
            // 单值带步进时从该值走到上限，`5/15` 在 0..=59 上等于 `5,20,35,50`。
            match step {
                None => {
                    self.set(start);
                    return Ok(());
                }
                Some(_) => (start, max),
            }
        };
        let step = step.unwrap_or(1);
        let mut at = start;
        while at <= end {
            self.set(at);
            at += step;
        }
        Ok(())
    }

    fn set(&mut self, value: u32) {
        let offset = value - self.min;
        self.bits[(offset / WORD_BITS) as usize] |= 1 << (offset % WORD_BITS);
    }

    pub(super) fn matches(&self, value: u32) -> bool {
        if value < self.min {
            return false;
        }
        let offset = value - self.min;
        let word = (offset / WORD_BITS) as usize;
        word < self.bits.len() && self.bits[word] & (1 << (offset % WORD_BITS)) != 0
    }

    pub(super) fn first(&self) -> Option<u32> {
        if self.bits[0] != 0 {
            return Some(self.min + self.bits[0].trailing_zeros());
        }
        if self.bits[1] != 0 {
            return Some(self.min + WORD_BITS + self.bits[1].trailing_zeros());
        }
        None
    }

    pub(super) fn last(&self) -> Option<u32> {
        if self.bits[1] != 0 {
            return Some(self.min + WORD_BITS + (WORD_BITS - 1 - self.bits[1].leading_zeros()));
        }
        if self.bits[0] != 0 {
            return Some(self.min + (WORD_BITS - 1 - self.bits[0].leading_zeros()));
        }
        None
    }

    pub(super) fn next_at_or_after(&self, value: u32) -> Option<u32> {
        if value <= self.min {
            return self.first();
        }
        let offset = value - self.min;
        if offset < WORD_BITS {
            let masked = self.bits[0] & (!0u128 << offset);
            if masked != 0 {
                return Some(self.min + masked.trailing_zeros());
            }
            if self.bits[1] != 0 {
                return Some(self.min + WORD_BITS + self.bits[1].trailing_zeros());
            }
            None
        } else if offset < 2 * WORD_BITS {
            let masked = self.bits[1] & (!0u128 << (offset - WORD_BITS));
            (masked != 0).then(|| self.min + WORD_BITS + masked.trailing_zeros())
        } else {
            None
        }
    }

    pub(super) fn prev_at_or_before(&self, value: u32) -> Option<u32> {
        if value < self.min {
            return None;
        }
        let offset = value - self.min;
        if offset >= 2 * WORD_BITS {
            return self.last();
        }
        if offset >= WORD_BITS {
            let mask = !0u128 >> (WORD_BITS - 1 - (offset - WORD_BITS));
            let masked = self.bits[1] & mask;
            if masked != 0 {
                return Some(self.min + WORD_BITS + (WORD_BITS - 1 - masked.leading_zeros()));
            }
            if self.bits[0] != 0 {
                return Some(self.min + (WORD_BITS - 1 - self.bits[0].leading_zeros()));
            }
            None
        } else {
            let mask = !0u128 >> (WORD_BITS - 1 - offset);
            let masked = self.bits[0] & mask;
            (masked != 0).then(|| self.min + (WORD_BITS - 1 - masked.leading_zeros()))
        }
    }
}

fn value(text: &str, min: u32, max: u32, names: &[&str]) -> Result<u32, Error> {
    if let Some(index) = names.iter().position(|name| *name == text) {
        // 名称按表内序号取值，与数字同一起点：`SUN` 是 1，`JAN` 是 1。
        return Ok(min + index as u32);
    }
    number(text, min, max)
}

fn number(text: &str, min: u32, max: u32) -> Result<u32, Error> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(Error::NotANumber(text.to_owned()));
    }
    let value: u32 = text
        .parse()
        .map_err(|_| Error::NotANumber(text.to_owned()))?;
    if (min..=max).contains(&value) {
        Ok(value)
    } else {
        Err(Error::OutOfRange {
            value: value.to_string(),
            min,
            max,
        })
    }
}

pub(super) fn months() -> &'static [&'static str] {
    &MONTHS
}

pub(super) fn weekdays() -> &'static [&'static str] {
    &WEEKDAYS
}

#[cfg(test)]
mod tests {
    use super::{months, weekdays, Field};

    #[test]
    fn star_and_question_mark_select_every_value() {
        let all = Field::parse("*", 0, 59, &[]).unwrap();
        assert!(all.matches(0) && all.matches(59) && !all.matches(60));
        let wildcard = Field::parse("?", 1, 31, &[]).unwrap();
        assert!(wildcard.matches(1) && wildcard.matches(31));
    }

    #[test]
    fn lists_ranges_and_steps_combine() {
        let field = Field::parse("1,5-7,*/20", 0, 59, &[]).unwrap();
        for value in [0, 1, 5, 6, 7, 20, 40] {
            assert!(field.matches(value), "{value}");
        }
        assert!(!field.matches(2));
        let stepped = Field::parse("10-20/5", 0, 59, &[]).unwrap();
        assert!(stepped.matches(10) && stepped.matches(15) && stepped.matches(20));
        assert!(!stepped.matches(25));
    }

    #[test]
    fn a_value_with_a_step_runs_to_the_upper_bound() {
        let field = Field::parse("50/3", 0, 59, &[]).unwrap();
        assert!(field.matches(50) && field.matches(53) && field.matches(56) && field.matches(59));
        assert!(!field.matches(47));
    }

    #[test]
    fn names_map_onto_the_numeric_range() {
        let month = Field::parse("JAN,MAR", 1, 12, months()).unwrap();
        assert!(month.matches(1) && month.matches(3) && !month.matches(2));
        let weekday = Field::parse("SUN-SAT", 1, 7, weekdays()).unwrap();
        assert!((1..=7).all(|day| weekday.matches(day)));
        let weekend = Field::parse("SUN,SAT", 1, 7, weekdays()).unwrap();
        assert!(weekend.matches(1) && weekend.matches(7) && !weekend.matches(2));
    }

    #[test]
    fn invalid_fields_name_the_reason() {
        assert!(Field::parse("", 0, 59, &[]).is_err());
        assert!(Field::parse("1,,2", 0, 59, &[]).is_err());
        assert!(Field::parse("60", 0, 59, &[]).is_err());
        assert!(Field::parse("9-5", 0, 59, &[]).is_err());
        assert!(Field::parse("*/0", 0, 59, &[]).is_err());
        assert!(Field::parse("ABC", 1, 12, months()).is_err());
        assert!(Field::parse("sun", 1, 7, weekdays()).is_err());
    }
}
