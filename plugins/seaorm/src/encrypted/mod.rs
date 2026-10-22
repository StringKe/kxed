//! 字段级加密列：列里存 `Crypto` 输出的 base64url 密文，读写时由调用方显式加解密，不挂自动 hook。

mod command;

use kxed_core::crypto::{Crypto, CryptoError};
use sea_orm::sea_query::{ArrayType, ColumnType, Nullable, ValueType, ValueTypeErr};
use sea_orm::{ColIdx, QueryResult, TryGetError, TryGetable, Value};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::fmt;
use std::marker::PhantomData;

/// 存 TEXT 的加密值，`T` 是解出的明文类型。`purpose` 由调用方按列取名（`"users.phone"`），进认证数据：
/// 一列的密文贴到另一列解不开。用当前 `app.key` 加密，`app.previous_keys` 里的旧密钥照样能解。
pub struct Encrypted<T> {
    token: String,
    value: PhantomData<fn() -> T>,
}

impl<T: Serialize> Encrypted<T> {
    /// 按 JSON 序列化后加密；明文过长是 `encrypt_failed`，取不到随机数是 `random_unavailable`。
    pub fn seal(crypto: &Crypto, purpose: &str, value: &T) -> Result<Self, CryptoError> {
        crypto.encrypt_json(purpose, value).map(Self::from_token)
    }
}

impl<T: DeserializeOwned> Encrypted<T> {
    /// 没有一把已配置的密钥解得开、内容被改或 `purpose` 不对时是 `CryptoError::Invalid`，`?` 成 `AppErr` 后是 400 `decrypt_failed`，不 panic。
    pub fn open(&self, crypto: &Crypto, purpose: &str) -> Result<T, CryptoError> {
        crypto.decrypt_json(purpose, &self.token)
    }
}

impl<T> Encrypted<T> {
    fn from_token(token: String) -> Self {
        Self {
            token,
            value: PhantomData,
        }
    }
}

impl<T> Clone for Encrypted<T> {
    fn clone(&self) -> Self {
        Self::from_token(self.token.clone())
    }
}

impl<T> PartialEq for Encrypted<T> {
    fn eq(&self, other: &Self) -> bool {
        self.token == other.token
    }
}

impl<T> Eq for Encrypted<T> {}

impl<T> fmt::Debug for Encrypted<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Encrypted(..)")
    }
}

impl<T> From<Encrypted<T>> for Value {
    fn from(encrypted: Encrypted<T>) -> Self {
        Value::String(Some(encrypted.token))
    }
}

impl<T> TryGetable for Encrypted<T> {
    fn try_get_by<I: ColIdx>(row: &QueryResult, index: I) -> Result<Self, TryGetError> {
        String::try_get_by(row, index).map(Self::from_token)
    }
}

impl<T> ValueType for Encrypted<T> {
    fn try_from(value: Value) -> Result<Self, ValueTypeErr> {
        match value {
            Value::String(Some(token)) => Ok(Self::from_token(token)),
            _ => Err(ValueTypeErr),
        }
    }

    fn type_name() -> String {
        "Encrypted".to_owned()
    }

    fn array_type() -> ArrayType {
        ArrayType::String
    }

    fn column_type() -> ColumnType {
        ColumnType::Text
    }
}

impl<T> Nullable for Encrypted<T> {
    fn null() -> Value {
        Value::String(None)
    }
}
