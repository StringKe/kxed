//! Cron 表达式的解析与 occurrence 推进，按 UTC 或指定时区的墙钟解释。

mod fields;
#[cfg(test)]
mod perf_bench;
mod schedule;

pub(crate) use schedule::Schedule;

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Error {
    Empty,
    EmptyItem,
    NotANumber(String),
    OutOfRange { value: String, min: u32, max: u32 },
    ReversedRange(String),
    Fields(usize),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("the expression is empty"),
            Self::EmptyItem => f.write_str("a field item between commas is empty"),
            Self::NotANumber(text) => write!(f, "`{text}` is not a number or a known name"),
            Self::OutOfRange { value, min, max } => {
                write!(f, "`{value}` is outside {min}..={max}")
            }
            Self::ReversedRange(range) => write!(f, "the range `{range}` runs backwards"),
            Self::Fields(count) => {
                write!(f, "6 or 7 fields are required; got {count}")
            }
        }
    }
}

impl std::error::Error for Error {}
