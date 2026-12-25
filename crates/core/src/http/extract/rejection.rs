//! 提取器拒绝错误类型，统一映射到 [`AppErr`] 响应。

use crate::handler::AppErr;
use crate::http::response::{IntoResponse, Response};
use http::StatusCode;

/// `RawPathSegments` 提取失败原因。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RawPathError {
    #[error("missing path parameters in request extensions")]
    MissingPathParams,
    #[error("invalid UTF-8 or percent-encoding in path parameter `{0}`")]
    InvalidUtf8InPathParam(String),
}

impl IntoResponse for RawPathError {
    fn into_response(self) -> Response {
        match self {
            Self::MissingPathParams => AppErr::wiring(self.to_string())
                .with_code("invalid_path")
                .into_response(),
            Self::InvalidUtf8InPathParam(_) => {
                AppErr::new(StatusCode::BAD_REQUEST, self.to_string())
                    .with_code("invalid_path")
                    .into_response()
            }
        }
    }
}

/// `Extension<T>` 缺失时的 500 拒绝错误。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("missing request extension `{type_name}`")]
pub struct ExtensionError {
    type_name: &'static str,
}

impl ExtensionError {
    pub fn missing<T: 'static>() -> Self {
        Self {
            type_name: std::any::type_name::<T>(),
        }
    }
}

impl IntoResponse for ExtensionError {
    fn into_response(self) -> Response {
        AppErr::wiring(self.to_string())
            .with_code("http_extension_missing")
            .into_response()
    }
}
