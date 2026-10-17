use serde_json::Value;
use std::borrow::Cow;
use std::time::{SystemTime, UNIX_EPOCH};

/// 表格与键值结果的单元格。
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Cell {
    Null,
    Text(String),
    Int(i64),
    Uint(u64),
    Float(f64),
    Bool(bool),
    /// 文本模式写 RFC3339（秒）；JSON 的键加 `_ms` 后缀、值为 Unix 毫秒，`None` 写 null。
    Time(Option<SystemTime>),
    /// 文本模式用 `, ` 连接，JSON 是字符串数组。
    List(Vec<String>),
}

impl Cell {
    /// `None` 得到 `Null`；时间列的空值要写 `Cell::from(None::<SystemTime>)`，JSON 键才保持 `_ms`。
    pub fn opt(value: Option<impl Into<Cell>>) -> Self {
        value.map_or(Self::Null, Into::into)
    }

    /// id 一类只实现 `Display` 的值：`Cell::display(order.id)`，不必先 `.to_string()`。
    pub fn display(value: impl std::fmt::Display) -> Self {
        Self::Text(value.to_string())
    }

    /// 文本模式的单元格内容；空值写 `-`。
    pub fn text(&self) -> String {
        match self {
            Self::Null | Self::Time(None) => "-".to_owned(),
            Self::Text(text) => text.clone(),
            Self::Int(value) => value.to_string(),
            Self::Uint(value) => value.to_string(),
            Self::Float(value) => value.to_string(),
            Self::Bool(value) => value.to_string(),
            Self::Time(Some(at)) => humantime::format_rfc3339_seconds(*at).to_string(),
            Self::List(items) if items.is_empty() => "-".to_owned(),
            Self::List(items) => items.join(", "),
        }
    }

    pub fn json(&self) -> Value {
        match self {
            Self::Null | Self::Time(None) => Value::Null,
            Self::Text(text) => Value::String(text.clone()),
            Self::Int(value) => Value::from(*value),
            Self::Uint(value) => Value::from(*value),
            Self::Float(value) => Value::from(*value),
            Self::Bool(value) => Value::Bool(*value),
            Self::Time(Some(at)) => Value::from(unix_millis(*at)),
            Self::List(items) => Value::from(items.clone()),
        }
    }

    /// JSON 里这个单元格所用的键：时间列是 `<column>_ms`，与死信 `failed_at_ms` 同一写法。
    pub fn json_key<'a>(&self, column: &'a str) -> Cow<'a, str> {
        match self {
            Self::Time(_) => Cow::Owned(format!("{column}_ms")),
            _ => Cow::Borrowed(column),
        }
    }
}

fn unix_millis(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH).map_or(0, |since| {
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
    })
}

macro_rules! cell_from {
    ($($source:ty => $variant:ident as $target:ty),* $(,)?) => {$(
        impl From<$source> for Cell {
            fn from(value: $source) -> Self {
                Self::$variant(<$target>::from(value))
            }
        }
    )*};
}

cell_from!(
    String => Text as String,
    &str => Text as String,
    &String => Text as String,
    i32 => Int as i64,
    i64 => Int as i64,
    u8 => Uint as u64,
    u16 => Uint as u64,
    u32 => Uint as u64,
    u64 => Uint as u64,
    f64 => Float as f64,
    bool => Bool as bool,
);

impl From<usize> for Cell {
    fn from(value: usize) -> Self {
        Self::Uint(u64::try_from(value).unwrap_or(u64::MAX))
    }
}

impl From<SystemTime> for Cell {
    fn from(at: SystemTime) -> Self {
        Self::Time(Some(at))
    }
}

impl From<Option<SystemTime>> for Cell {
    fn from(at: Option<SystemTime>) -> Self {
        Self::Time(at)
    }
}

impl From<Vec<String>> for Cell {
    fn from(items: Vec<String>) -> Self {
        Self::List(items)
    }
}

impl From<&[&str]> for Cell {
    fn from(items: &[&str]) -> Self {
        Self::List(items.iter().map(|item| (*item).to_owned()).collect())
    }
}
