// Licensed to the Apache Software Foundation (ASF) under one
// or more contributor license agreements.  See the NOTICE file
// distributed with this work for additional information
// regarding copyright ownership.  The ASF licenses this file
// to you under the Apache License, Version 2.0 (the
// "License"); you may not use this file except in compliance
// with the License.  You may obtain a copy of the License at
//
//   http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing,
// software distributed under the License is distributed on an
// "AS IS" BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY
// KIND, either express or implied.  See the License for the
// specific language governing permissions and limitations
// under the License.
use std::fmt::{Debug, Display, Formatter};
use std::str::FromStr;
use std::time::Duration;

use http::header::HeaderValue;

use crate::{Error, Result};

/// Provides deferred parsing of a value
///
/// This allows builders to defer fallibility to build
#[derive(Debug, Clone)]
pub(crate) enum ConfigValue<T> {
    Parsed(T),
    Deferred(String),
}

impl<T: Display> Display for ConfigValue<T> {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Parsed(v) => write!(f, "{v}"),
            Self::Deferred(v) => write!(f, "{v}"),
        }
    }
}

impl<T> From<T> for ConfigValue<T> {
    fn from(value: T) -> Self {
        Self::Parsed(value)
    }
}

impl<T: Parse + Clone> ConfigValue<T> {
    pub(crate) fn parse(&mut self, v: impl Into<String>) {
        *self = Self::Deferred(v.into())
    }

    pub(crate) fn get(&self) -> Result<T> {
        match self {
            Self::Parsed(v) => Ok(v.clone()),
            Self::Deferred(v) => T::parse(v),
        }
    }
}

impl<T: Default> Default for ConfigValue<T> {
    fn default() -> Self {
        Self::Parsed(T::default())
    }
}

/// A value that can be stored in [`ConfigValue`]
pub(crate) trait Parse: Sized {
    fn parse(v: &str) -> Result<Self>;
}

impl Parse for bool {
    fn parse(v: &str) -> Result<Self> {
        let lower = v.to_ascii_lowercase();
        match lower.as_str() {
            "1" | "true" | "on" | "yes" | "y" => Ok(true),
            "0" | "false" | "off" | "no" | "n" => Ok(false),
            _ => Err(Error::Generic {
                store: "Config",
                source: format!("failed to parse \"{v}\" as boolean").into(),
            }),
        }
    }
}

impl Parse for Duration {
    fn parse(v: &str) -> Result<Self> {
        parse_human_duration(v).ok_or_else(|| Error::Generic {
            store: "Config",
            source: format!("failed to parse \"{v}\" as Duration").into(),
        })
    }
}

impl Parse for usize {
    fn parse(v: &str) -> Result<Self> {
        Self::from_str(v).map_err(|_| Error::Generic {
            store: "Config",
            source: format!("failed to parse \"{v}\" as usize").into(),
        })
    }
}

impl Parse for u32 {
    fn parse(v: &str) -> Result<Self> {
        Self::from_str(v).map_err(|_| Error::Generic {
            store: "Config",
            source: format!("failed to parse \"{v}\" as u32").into(),
        })
    }
}

impl Parse for HeaderValue {
    fn parse(v: &str) -> Result<Self> {
        Self::from_str(v).map_err(|_| Error::Generic {
            store: "Config",
            source: format!("failed to parse \"{v}\" as HeaderValue").into(),
        })
    }
}

pub(crate) fn fmt_duration(duration: &ConfigValue<Duration>) -> String {
    match duration {
        ConfigValue::Parsed(v) => format_human_duration(*v),
        ConfigValue::Deferred(v) => v.clone(),
    }
}

// kxed patch: humantime 2.4.0 命中 RUSTSEC-2026-0542，这里内联同一套 `<数字><单位>` 语法。
fn unit_seconds(unit: &str) -> Option<u64> {
    Some(match unit {
        "nanos" | "nsec" | "ns" => return None,
        "usec" | "us" | "µs" => return None,
        "millis" | "msec" | "ms" => return None,
        "seconds" | "second" | "secs" | "sec" | "s" => 1,
        "minutes" | "minute" | "min" | "mins" | "m" => 60,
        "hours" | "hour" | "hr" | "hrs" | "h" => 3_600,
        "days" | "day" | "d" => 86_400,
        "weeks" | "week" | "wk" | "wks" | "w" => 604_800,
        "months" | "month" | "M" => 2_630_016,
        "years" | "year" | "yr" | "yrs" | "y" => 31_557_600,
        _ => return None,
    })
}

fn unit_nanos(unit: &str) -> Option<u64> {
    Some(match unit {
        "nanos" | "nsec" | "ns" => 1,
        "usec" | "us" | "µs" => 1_000,
        "millis" | "msec" | "ms" => 1_000_000,
        _ => return unit_seconds(unit).map(|seconds| seconds * 1_000_000_000),
    })
}

fn parse_human_duration(text: &str) -> Option<Duration> {
    if text.trim() == "0" {
        return Some(Duration::ZERO);
    }
    let bytes = text.as_bytes();
    let mut at = 0;
    let mut total: u128 = 0;
    let mut any = false;
    while at < bytes.len() {
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if at == bytes.len() {
            break;
        }
        let digits = at;
        while at < bytes.len() && bytes[at].is_ascii_digit() {
            at += 1;
        }
        if at == digits {
            return None;
        }
        let value: u128 = text[digits..at].parse().ok()?;
        let start = at;
        while at < bytes.len() && !bytes[at].is_ascii_whitespace() && !bytes[at].is_ascii_digit() {
            at += 1;
        }
        let nanos = unit_nanos(&text[start..at])?;
        total = total.checked_add(value.checked_mul(u128::from(nanos))?)?;
        any = true;
    }
    if !any {
        return None;
    }
    let nanos = u64::try_from(total).ok()?;
    Some(Duration::new(nanos / 1_000_000_000, (nanos % 1_000_000_000) as u32))
}

fn format_human_duration(value: Duration) -> String {
    if value.is_zero() {
        return "0s".to_string();
    }
    let seconds = value.as_secs();
    let nanos = value.subsec_nanos();
    let mut parts = Vec::new();
    let mut push = |value: u64, unit: &str, plural: bool| {
        if value > 0 {
            let suffix = if plural && value > 1 { "s" } else { "" };
            parts.push(format!("{value}{unit}{suffix}"));
        }
    };
    push(seconds / 31_557_600, "year", true);
    push(seconds % 31_557_600 / 2_630_016, "month", true);
    push(seconds % 2_630_016 / 86_400, "day", true);
    push(seconds % 86_400 / 3_600, "h", false);
    push(seconds % 3_600 / 60, "m", false);
    push(seconds % 60, "s", false);
    push(u64::from(nanos / 1_000_000), "ms", false);
    push(u64::from(nanos / 1_000 % 1_000), "us", false);
    push(u64::from(nanos % 1_000), "ns", false);
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn test_parse_duration() {
        let duration = Duration::from_secs(60);
        assert_eq!(Duration::parse("60 seconds").unwrap(), duration);
        assert_eq!(Duration::parse("60 s").unwrap(), duration);
        assert_eq!(Duration::parse("60s").unwrap(), duration)
    }
}
