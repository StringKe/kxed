//! 路径参数提取器 `Path<T>` 与 `RawPathSegments`，严格校验百分号编码与 UTF-8。

use super::path_de::{PathDeError, PathDeserializer};
use super::rejection::RawPathError;
use super::{FromRequestParts, OptionalFromRequestParts};
use crate::handler::AppErr;
use http::StatusCode;
use http::request::Parts;
use serde::de::DeserializeOwned;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

/// 路由器匹配后注入请求扩展的原始（未解码）路径参数对。
#[derive(Clone, Debug, Default)]
pub(crate) struct PathParams(pub(crate) Arc<[(Box<str>, Box<str>)]>);

/// 解码后的原始路径参数列表。
#[derive(Clone, Debug)]
pub struct RawPathSegments(Vec<(Box<str>, String)>);

impl RawPathSegments {
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(k, v)| (k.as_ref(), v.as_str()))
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(k, _)| k.as_ref() == name)
            .map(|(_, v)| v.as_str())
    }
}

impl<S: Send + Sync> FromRequestParts<S> for RawPathSegments {
    type Rejection = RawPathError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let params = parts
            .extensions
            .get::<PathParams>()
            .ok_or(RawPathError::MissingPathParams)?;
        decode_all(params)
    }
}

fn decode_all(params: &PathParams) -> Result<RawPathSegments, RawPathError> {
    let mut decoded = Vec::with_capacity(params.0.len());
    for (k, v) in params.0.iter() {
        let value = strict_percent_decode(v)
            .ok_or_else(|| RawPathError::InvalidUtf8InPathParam(k.to_string()))?;
        decoded.push((k.clone(), value));
    }
    Ok(RawPathSegments(decoded))
}

/// 百分号解码：合法 `%XX` 字节序列解码，非十六进制 `%` 字面保留，最终拒绝非法 UTF-8。
pub(crate) fn strict_percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// 路径参数提取器；解析失败返回 400 `invalid_path`，路由模板与类型不符返回 500 `invalid_path`。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Path<T>(pub T);

impl<T> Deref for Path<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> DerefMut for Path<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<T> From<T> for Path<T> {
    fn from(value: T) -> Self {
        Self(value)
    }
}

impl<T, S> FromRequestParts<S> for Path<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let Some(raw) = parts.extensions.get::<PathParams>() else {
            return Err(AppErr::wiring("missing path params").with_code("invalid_path"));
        };
        let decoded = decode_all(raw).map_err(|err| {
            AppErr::new(StatusCode::BAD_REQUEST, err.to_string()).with_code("invalid_path")
        })?;
        let value =
            T::deserialize(PathDeserializer(&decoded.0)).map_err(PathDeError::into_app_err)?;
        Ok(Self(value))
    }
}

impl<T, S> OptionalFromRequestParts<S> for Path<T>
where
    T: DeserializeOwned + Send + 'static,
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &S,
    ) -> Result<Option<Self>, Self::Rejection> {
        let Some(raw) = parts.extensions.get::<PathParams>() else {
            return Ok(None);
        };
        if raw.0.is_empty() {
            return Ok(None);
        }
        <Path<T> as FromRequestParts<S>>::from_request_parts(parts, state)
            .await
            .map(Some)
    }
}
