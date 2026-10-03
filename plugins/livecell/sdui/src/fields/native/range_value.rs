//! RangePicker 的字段值：ISO 8601 区间写法 `YYYY-MM-DD/YYYY-MM-DD`。它和 DatePicker 一样是一个字符串，
//! store、`bind`、`required` 与提交面因此沿用同一套字符串语义，未填写就是空串。

use super::civil::CivilDate;
use serde_json::Value;

const SEPARATOR: char = '/';

/// 解析后的日期区间。两端各自可能缺席：浏览器在用户只填了一端时写出 `2026-01-01/`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DateRange {
    pub start: Option<String>,
    pub end: Option<String>,
}

impl DateRange {
    pub fn new(start: impl Into<String>, end: impl Into<String>) -> Self {
        Self {
            start: Some(start.into()).filter(|text: &String| !text.is_empty()),
            end: Some(end.into()).filter(|text: &String| !text.is_empty()),
        }
    }

    /// 空串是未填写。缺少 `/`、任一端不是合法的 `YYYY-MM-DD` 时返回 `None`。
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return Some(Self::default());
        }
        let (start, end) = text.split_once(SEPARATOR)?;
        Some(Self {
            start: endpoint(start)?,
            end: endpoint(end)?,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.start.is_none() && self.end.is_none()
    }

    pub fn is_complete(&self) -> bool {
        self.start.is_some() && self.end.is_some()
    }

    /// 字段值的写法，两端都缺席时是空串。
    pub fn to_value(&self) -> String {
        if self.is_empty() {
            return String::new();
        }
        format!(
            "{}{SEPARATOR}{}",
            self.start.as_deref().unwrap_or_default(),
            self.end.as_deref().unwrap_or_default()
        )
    }
}

/// 外层 `None` 是非法端点，内层 `None` 是空端点。只收规范写法，ISO 字符串的字典序因此就是时间序。
fn endpoint(text: &str) -> Option<Option<String>> {
    let text = text.trim();
    if text.is_empty() {
        return Some(None);
    }
    let date = CivilDate::parse(text)?;
    (date.iso() == text).then(|| Some(text.to_string()))
}

/// 区间规则：形状合法、两端同时填写、开始不晚于结束。空值放行，必填交给 `required`。
pub(super) fn check_shape(value: Option<&Value>) -> Result<(), String> {
    let range = match value {
        None | Some(Value::Null) => return Ok(()),
        Some(Value::String(text)) => DateRange::parse(text),
        Some(_) => None,
    };
    let Some(range) = range else {
        return Err("The :attribute field is not a valid date range.".to_string());
    };
    match (&range.start, &range.end) {
        (None, None) => Ok(()),
        (Some(start), Some(end)) if start > end => {
            Err("The :attribute start date must not be after the end date.".to_string())
        }
        (Some(_), Some(_)) => Ok(()),
        _ => Err("The :attribute field requires both a start and an end date.".to_string()),
    }
}

/// 读出区间两端，形状不合法时交给 `check_shape` 报错，这里不重复报。
pub(super) fn endpoints(value: Option<&Value>) -> DateRange {
    value
        .and_then(Value::as_str)
        .and_then(DateRange::parse)
        .unwrap_or_default()
}
