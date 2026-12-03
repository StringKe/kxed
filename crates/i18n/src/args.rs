/// 文案插值参数。数字参数参与 Fluent 的复数规则选择。
#[derive(Clone, Debug, PartialEq)]
pub enum MessageArg {
    Text(String),
    Number(f64),
}

impl From<&str> for MessageArg {
    fn from(value: &str) -> Self {
        Self::Text(value.to_string())
    }
}

impl From<String> for MessageArg {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<f64> for MessageArg {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl From<i64> for MessageArg {
    fn from(value: i64) -> Self {
        Self::Number(value as f64)
    }
}
