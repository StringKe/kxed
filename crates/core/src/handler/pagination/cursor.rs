use super::invalid;
use crate::handler::AppErr;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// 游标在 URL 里的最大长度。排序列是长文本时签发的游标可能超过它，此时下一次请求是 400，排序列应选短值。
pub const MAX_CURSOR_BYTES: usize = 2048;

/// 一页最后一条记录在排序上的位置，按排序列顺序存放列值（通常是排序列加主键）。
/// URL 里是 JSON 数组的 base64url（无 padding），只是编码，不防篡改；查询仍要按 `Viewer` 加权限条件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor {
    values: Vec<Value>,
    token: String,
}

impl Cursor {
    pub fn new(values: Vec<Value>) -> Self {
        let token = URL_SAFE_NO_PAD.encode(Value::Array(values.clone()).to_string());
        Self { values, token }
    }

    /// 解析 `after` 参数；不是 base64url、不是 JSON 数组或超过 [`MAX_CURSOR_BYTES`] 时是 400 `invalid_page`。
    pub fn parse(token: &str) -> Result<Self, AppErr> {
        if token.len() > MAX_CURSOR_BYTES {
            return Err(invalid("after", "cursor is too long"));
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(token)
            .map_err(|_| invalid("after", "cursor is not base64url"))?;
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(Value::Array(values)) => Ok(Self::new(values)),
            _ => Err(invalid("after", "cursor is not a list of column values")),
        }
    }

    /// 按排序列顺序的列值。
    pub fn values(&self) -> &[Value] {
        &self.values
    }

    /// 把列值解成排序列的 Rust 类型，例如 `(DateTime<Utc>, i64)`；个数或类型不符是 400 `invalid_page`。
    pub fn decode<T: DeserializeOwned>(&self) -> Result<T, AppErr> {
        T::deserialize(Value::Array(self.values.clone()))
            .map_err(|_| invalid("after", "cursor does not match the sort columns"))
    }

    /// URL 里的形式，[`Cursor::parse`] 的逆运算。
    pub fn token(&self) -> &str {
        &self.token
    }
}
