use crate::handler::AppErr;
use crate::{Identity, RequestContext};
use axum::extract::{FromRequestParts, OptionalFromRequestParts};
use axum::http::request::Parts;
use axum::http::HeaderName;

const IDEMPOTENCY_KEY: HeaderName = HeaderName::from_static("idempotency-key");
const INVALID: &str = "task_invalid_idempotency_key";

/// 客户端的 `Idempotency-Key` 请求头，交给 `.key(..)`；可选时写 `Option<IdempotencyKeyHeader>` 交给 `.maybe_key(..)`。
/// Task 与 Event 的键在 `(声明名字, key)` 内跨调用者共享，所以已认证请求的键前面自动拼上 primary guard 与 subject；
/// 只看 primary 是因为它由路由决定，键不随客户端多带的凭据变化，只在其他 guard 上登录的请求按匿名处理。认证存储不可用时返回 503。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdempotencyKeyHeader(pub String);

impl IdempotencyKeyHeader {
    /// 交给 `.key(..)` 的完整键：已认证请求是 `<guard>:<subject 字节数>:<subject>:<客户端键>`，匿名请求是客户端键原文。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// subject 带字节数前缀，含 `:` 的 subject 与客户端键拼不出另一个主体的键。
fn scoped(identity: &Identity, key: &str) -> String {
    let subject = identity.subject();
    format!("{}:{}:{subject}:{key}", identity.guard(), subject.len())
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
    let context = parts.extensions.get::<RequestContext>();
    if context.is_some_and(RequestContext::identity_unavailable) {
        return Err(AppErr::authentication_unavailable());
    }
    let key = match context.and_then(RequestContext::identity) {
        Some(identity) => scoped(&identity, value),
        None => value.to_owned(),
    };
    Ok(Some(IdempotencyKeyHeader(key)))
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

    fn signed_in(subject: &str, value: &'static str) -> Parts {
        let mut parts = parts(Some(HeaderValue::from_static(value)));
        let context = RequestContext::new("request", crate::plugin::AppState::default());
        let guard = crate::GuardName::new("user").unwrap();
        let identity = Identity::new(guard, subject, "session").unwrap();
        context.set_identity(std::sync::Arc::new(identity)).unwrap();
        parts.extensions.insert(context);
        parts
    }

    async fn extract(mut parts: Parts) -> Result<Option<IdempotencyKeyHeader>, AppErr> {
        <IdempotencyKeyHeader as OptionalFromRequestParts<()>>::from_request_parts(&mut parts, &())
            .await
    }

    #[tokio::test]
    async fn the_same_client_key_from_two_subjects_yields_two_keys() {
        let alice = extract(signed_in("alice", "order-42"))
            .await
            .unwrap()
            .unwrap();
        let bob = extract(signed_in("bob", "order-42"))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(alice.as_str(), "user:5:alice:order-42");
        assert_ne!(alice, bob);
        let colon = extract(signed_in("a:b", "c")).await.unwrap().unwrap();
        let split = extract(signed_in("a", "b:c")).await.unwrap().unwrap();
        assert_ne!(colon, split);
    }

    #[tokio::test]
    async fn an_unavailable_authentication_store_is_a_503_not_an_unscoped_key() {
        let mut parts = parts(Some(HeaderValue::from_static("order-42")));
        let context = RequestContext::new("request", crate::plugin::AppState::default());
        let guard = crate::GuardName::new("user").unwrap();
        let mut identities = crate::IdentitySet::new(Some(guard.clone()));
        identities.mark_unavailable(guard);
        context.set_identities(identities).unwrap();
        parts.extensions.insert(context);
        let error = extract(parts).await.unwrap_err();
        assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(error.code(), Some("authentication_unavailable"));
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
