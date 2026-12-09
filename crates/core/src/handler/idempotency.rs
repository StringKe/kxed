use crate::handler::AppErr;
use crate::RequestContext;
use axum::extract::{FromRequestParts, OptionalFromRequestParts};
use axum::http::request::Parts;
use axum::http::HeaderName;

const IDEMPOTENCY_KEY: HeaderName = HeaderName::from_static("idempotency-key");
const INVALID: &str = "task_invalid_idempotency_key";

/// 客户端的 `Idempotency-Key` 请求头，交给 `.key(..)`；可选时写 `Option<IdempotencyKeyHeader>` 交给 `.maybe_key(..)`。
/// Task 与 Event 的键在 `(声明名字, key)` 内跨调用者共享，所以键前面总带调用方作用域，见 [`IdempotencyKeyHeader::scope`]；
/// 只看 primary guard 是因为它由路由决定，键不随客户端多带的凭据变化。认证存储不可用时返回 503。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdempotencyKeyHeader(String);

impl IdempotencyKeyHeader {
    /// 按请求的 primary guard 身份给客户端键加作用域，extractor 与 handler 自己拼键（传 `ctx.request_context()`）共用这一个入口。
    /// 已认证且无租户是 `<guard>:<subject 字节数>:<subject>:<key>`，有租户是 `<guard>:t:<tenant 字节数>:<tenant>:<subject 字节数>:<subject>:<key>`，匿名是 `-:<key>`：
    /// guard 名以小写字母开头，三类键不相交；tenant 与 subject 均带字节数前缀，含 `:` 的值拼不出别人的键。
    /// 全部匿名请求共享 `-:`，匿名接口的客户端键要不可猜。认证存储不可用时返回 503，不落进匿名作用域。按 `(guard, tenant, subject)` 隔离，同一 subject 在不同租户下不串响应也不误冲突。
    pub fn scope(context: Option<&RequestContext>, key: &str) -> Result<Self, AppErr> {
        if context.is_some_and(RequestContext::is_identity_unavailable) {
            return Err(AppErr::authentication_unavailable());
        }
        let identity = context.and_then(RequestContext::identity);
        Ok(Self(match identity.as_deref() {
            Some(identity) => {
                let subject = identity.subject();
                match identity.tenant() {
                    Some(tenant) => format!(
                        "{}:t:{}:{tenant}:{}:{subject}:{key}",
                        identity.guard(),
                        tenant.len(),
                        subject.len()
                    ),
                    None => format!("{}:{}:{subject}:{key}", identity.guard(), subject.len()),
                }
            }
            None => format!("-:{key}"),
        }))
    }

    /// 请求头里的原始客户端键，不加作用域：`/_rpc` 读它交给 procedure 流水线的 `Caller`，作用域由流水线按调用方身份加。
    /// 没有这个头返回 `None`；重复头、非可见 ASCII、空值或纯空白是 400 `task_invalid_idempotency_key`。
    pub fn client_key(headers: &axum::http::HeaderMap) -> Result<Option<String>, AppErr> {
        let mut values = headers.get_all(IDEMPOTENCY_KEY).iter();
        let value = match (values.next(), values.next()) {
            (None, _) => return Ok(None),
            (Some(value), None) => value,
            (Some(_), Some(_)) => {
                return Err(invalid("duplicate idempotency-key headers are not allowed"));
            }
        };
        let value = value
            .to_str()
            .map_err(|_| invalid("idempotency-key must be visible ASCII"))?;
        Self::check_client_key(value).map(|key| Some(key.to_owned()))
    }

    /// 与 [`IdempotencyKeyHeader::client_key`] 同一条规则，给没有 HTTP 头的入口（Tauri IPC）。
    pub fn check_client_key(value: &str) -> Result<&str, AppErr> {
        if value.trim().is_empty() {
            return Err(invalid("idempotency-key must not be empty or whitespace"));
        }
        if !value
            .bytes()
            .all(|byte| byte.is_ascii_graphic() || byte == b' ')
        {
            return Err(invalid("idempotency-key must be visible ASCII"));
        }
        Ok(value)
    }

    /// 交给 `.key(..)` 的完整键，格式见 [`IdempotencyKeyHeader::scope`]。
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
    let Some(value) = IdempotencyKeyHeader::client_key(&parts.headers)? else {
        return Ok(None);
    };
    IdempotencyKeyHeader::scope(parts.extensions.get::<RequestContext>(), &value).map(Some)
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
    use crate::Identity;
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
    async fn an_anonymous_header_becomes_a_key_in_the_anonymous_scope() {
        let header = HeaderValue::from_static("order-42");
        let key = optional(Some(header.clone())).await.unwrap().unwrap();
        assert_eq!(key.as_str(), "-:order-42");
        assert_eq!(String::from(key), "-:order-42");
        let key = required(Some(header)).await.unwrap();
        assert_eq!(key, IdempotencyKeyHeader::scope(None, "order-42").unwrap());
    }

    #[tokio::test]
    async fn an_absent_header_is_none_or_a_coded_400_when_required() {
        assert_eq!(optional(None).await.unwrap(), None);
        let error = required(None).await.unwrap_err();
        assert_eq!(error.status(), StatusCode::BAD_REQUEST);
        assert_eq!(error.code(), Some(INVALID));
    }

    #[tokio::test]
    async fn an_empty_header_is_a_coded_400_with_or_without_an_identity() {
        let anonymous = optional(Some(HeaderValue::from_static(""))).await;
        let signed_in = extract(signed_in("alice", "")).await;
        for error in [anonymous.unwrap_err(), signed_in.unwrap_err()] {
            assert_eq!(error.status(), StatusCode::BAD_REQUEST);
            assert_eq!(error.code(), Some(INVALID));
        }
    }

    #[tokio::test]
    async fn an_anonymous_key_cannot_take_a_signed_in_users_key() {
        let alice = extract(signed_in("alice", "order-42"))
            .await
            .unwrap()
            .unwrap();
        let forged = HeaderValue::from_static("user:5:alice:order-42");
        let anonymous = optional(Some(forged)).await.unwrap().unwrap();
        assert_ne!(anonymous, alice);
        assert!(crate::GuardName::new("-").is_err());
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

    #[tokio::test]
    async fn all_four_entry_points_agree_on_every_single_byte_header_value() {
        for byte in 0u8..=255 {
            let Ok(hv) = HeaderValue::from_bytes(&[byte]) else {
                continue;
            };
            let mut headers = axum::http::HeaderMap::new();
            headers.insert(IDEMPOTENCY_KEY, hv.clone());
            let expected_ok = byte.is_ascii_graphic();
            assert_eq!(
                IdempotencyKeyHeader::client_key(&headers).is_ok(),
                expected_ok,
                "client_key mismatch for byte 0x{byte:02x}"
            );
            assert_eq!(
                optional(Some(hv.clone())).await.is_ok(),
                expected_ok,
                "OptionalFromRequestParts mismatch for byte 0x{byte:02x}"
            );
            assert_eq!(
                required(Some(hv)).await.is_ok(),
                expected_ok,
                "FromRequestParts mismatch for byte 0x{byte:02x}"
            );
        }
    }

    #[tokio::test]
    async fn duplicate_and_whitespace_only_headers_are_rejected_with_400() {
        let mut headers = axum::http::HeaderMap::new();
        headers.append(IDEMPOTENCY_KEY, HeaderValue::from_static("k1"));
        headers.append(IDEMPOTENCY_KEY, HeaderValue::from_static("k2"));
        let err = IdempotencyKeyHeader::client_key(&headers).unwrap_err();
        assert_eq!(err.status(), StatusCode::BAD_REQUEST);
        assert_eq!(err.code(), Some(INVALID));

        let mut req = Request::new(());
        req.headers_mut()
            .append(IDEMPOTENCY_KEY, HeaderValue::from_static("k1"));
        req.headers_mut()
            .append(IDEMPOTENCY_KEY, HeaderValue::from_static("k1"));
        let err = extract(req.into_parts().0).await.unwrap_err();
        assert_eq!(err.status(), StatusCode::BAD_REQUEST);
        assert_eq!(err.code(), Some(INVALID));

        for blank in [" ", "   ", "\t"] {
            assert!(IdempotencyKeyHeader::check_client_key(blank).is_err());
        }
        assert_eq!(
            IdempotencyKeyHeader::check_client_key("order 42").unwrap(),
            "order 42"
        );
    }

    fn signed_in_tenant(subject: &str, tenant: &str, value: &'static str) -> Parts {
        let mut parts = parts(Some(HeaderValue::from_static(value)));
        let context = RequestContext::new("request", crate::plugin::AppState::default());
        let guard = crate::GuardName::new("user").unwrap();
        let identity = Identity::new(guard, subject, "session")
            .unwrap()
            .with_tenant(tenant)
            .unwrap();
        context.set_identity(std::sync::Arc::new(identity)).unwrap();
        parts.extensions.insert(context);
        parts
    }

    #[tokio::test]
    async fn same_subject_and_key_across_different_tenants_do_not_collide() {
        let tenant_a = extract(signed_in_tenant("alice", "acme", "create-1"))
            .await
            .unwrap()
            .unwrap();
        let tenant_b = extract(signed_in_tenant("alice", "beta", "create-1"))
            .await
            .unwrap()
            .unwrap();
        let no_tenant = extract(signed_in("alice", "create-1"))
            .await
            .unwrap()
            .unwrap();
        assert_ne!(tenant_a, tenant_b);
        assert_ne!(tenant_a, no_tenant);
        assert_ne!(tenant_b, no_tenant);

        // 含冒号的租户与 subject 经长度前缀分帧后也不能拼出同一键。
        let split_1 = extract(signed_in_tenant("b", "a:1", "k"))
            .await
            .unwrap()
            .unwrap();
        let split_2 = extract(signed_in_tenant("1:b", "a", "k"))
            .await
            .unwrap()
            .unwrap();
        assert_ne!(split_1, split_2);
    }
}
