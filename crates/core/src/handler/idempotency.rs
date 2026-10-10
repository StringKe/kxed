use crate::handler::AppErr;
use axum::extract::{FromRequestParts, OptionalFromRequestParts};
use axum::http::request::Parts;
use axum::http::HeaderName;

const IDEMPOTENCY_KEY: HeaderName = HeaderName::from_static("idempotency-key");
const INVALID: &str = "task_invalid_idempotency_key";

/// 客户端的 `Idempotency-Key` 请求头，交给 `.key(..)`；可选时写 `Option<IdempotencyKeyHeader>` 交给 `.maybe_key(..)`。
/// 值不是可见 ASCII 时返回 400，code 与 `.await` 时校验长度的结果同为 `task_invalid_idempotency_key`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdempotencyKeyHeader(pub String);

impl IdempotencyKeyHeader {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<IdempotencyKeyHeader> for String {
    fn from(header: IdempotencyKeyHeader) -> Self {
        header.0
    }
}

fn invalid(message: &'static str) -> AppErr {
    AppErr::bad_request(message).with_code(INVALID)
}

fn read(parts: &Parts) -> Result<Option<IdempotencyKeyHeader>, AppErr> {
    let Some(value) = parts.headers.get(IDEMPOTENCY_KEY) else {
        return Ok(None);
    };
    let value = value
        .to_str()
        .map_err(|_| invalid("idempotency-key must be visible ASCII"))?;
    Ok(Some(IdempotencyKeyHeader(value.to_owned())))
}

impl<S: Send + Sync> FromRequestParts<S> for IdempotencyKeyHeader {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, AppErr> {
        let missing = || invalid("idempotency-key header is required");
        read(parts)?.ok_or_else(missing)
    }
}

impl<S: Send + Sync> OptionalFromRequestParts<S> for IdempotencyKeyHeader {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Option<Self>, AppErr> {
        read(parts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderValue, Request, StatusCode};

    fn parts(value: Option<HeaderValue>) -> Parts {
        let mut request = Request::new(());
        if let Some(value) = value {
            request.headers_mut().insert(IDEMPOTENCY_KEY, value);
        }
        request.into_parts().0
    }

    async fn optional(value: Option<HeaderValue>) -> Result<Option<IdempotencyKeyHeader>, AppErr> {
        let mut parts = parts(value);
        <IdempotencyKeyHeader as OptionalFromRequestParts<()>>::from_request_parts(&mut parts, &())
            .await
    }

    async fn required(value: Option<HeaderValue>) -> Result<IdempotencyKeyHeader, AppErr> {
        let mut parts = parts(value);
        <IdempotencyKeyHeader as FromRequestParts<()>>::from_request_parts(&mut parts, &()).await
    }

    #[tokio::test]
    async fn a_visible_ascii_header_becomes_the_key() {
        let header = HeaderValue::from_static("order-42");
        let key = optional(Some(header.clone())).await.unwrap().unwrap();
        assert_eq!(key.as_str(), "order-42");
        assert_eq!(String::from(key), "order-42");
        let key = required(Some(header)).await.unwrap();
        assert_eq!(key, IdempotencyKeyHeader("order-42".to_owned()));
    }

    #[tokio::test]
    async fn an_absent_header_is_none_or_a_coded_400_when_required() {
        assert_eq!(optional(None).await.unwrap(), None);
        let error = required(None).await.unwrap_err();
        assert_eq!(error.status(), StatusCode::BAD_REQUEST);
        assert_eq!(error.code(), Some(INVALID));
    }

    #[tokio::test]
    async fn a_non_ascii_header_is_the_same_400_as_an_invalid_key() {
        let value = HeaderValue::from_bytes("订单".as_bytes()).unwrap();
        let optional = optional(Some(value.clone())).await.unwrap_err();
        let required = required(Some(value)).await.unwrap_err();
        for error in [optional, required] {
            assert_eq!(error.status(), StatusCode::BAD_REQUEST);
            assert_eq!(error.code(), Some(INVALID));
        }
    }
}
