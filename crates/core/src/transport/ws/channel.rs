use crate::handler::AppErr;
use std::str::FromStr;

/// 模式里 `{name}` 段匹配到的值，例如 `orders.{id}` 匹配 `orders.42` 时 `get::<i64>("id")` 返回 42。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChannelParams(Vec<(String, String)>);

impl ChannelParams {
    #[doc(hidden)]
    pub fn new(params: impl IntoIterator<Item = (String, String)>) -> Self {
        Self(params.into_iter().collect())
    }

    pub fn raw(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// 缺这个参数或解析失败返回 400。
    pub fn get<T: FromStr>(&self, name: &str) -> Result<T, AppErr> {
        let raw = self
            .raw(name)
            .ok_or_else(|| AppErr::bad_request(format!("topic parameter {name} is missing")))?;
        raw.parse()
            .map_err(|_| AppErr::bad_request(format!("topic parameter {name} is malformed")))
    }
}
