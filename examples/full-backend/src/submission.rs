use kxed::axum::http::{HeaderMap, HeaderName, StatusCode};
use kxed::prelude::*;
use kxed::IdempotencyKey;

const IDEMPOTENCY_KEY: HeaderName = HeaderName::from_static("idempotency-key");

/// 幂等键由客户端给出：按内容派生会把两次正当的相同提交合并成一个 Task。
pub(super) fn with_client_key(
    options: TaskOptions,
    headers: &HeaderMap,
) -> Result<TaskOptions, AppErr> {
    let Some(value) = headers.get(IDEMPOTENCY_KEY) else {
        return Ok(options);
    };
    let value = value.to_str().map_err(|_| {
        AppErr::new(
            StatusCode::BAD_REQUEST,
            "idempotency-key must be visible ASCII",
        )
    })?;
    let key = IdempotencyKey::new(value)
        .map_err(|error| AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    Ok(options.with_idempotency_key(key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_idempotency_key_is_attached_and_validated() {
        let options = TaskOptions::new(64).unwrap();
        let mut headers = HeaderMap::new();
        let plain = with_client_key(options.clone(), &headers).unwrap();
        assert!(plain.idempotency_key().is_none());
        headers.insert(IDEMPOTENCY_KEY, "order-42".parse().unwrap());
        let keyed = with_client_key(options.clone(), &headers).unwrap();
        assert_eq!(keyed.idempotency_key().unwrap().as_str(), "order-42");
        headers.insert(IDEMPOTENCY_KEY, "x".repeat(300).parse().unwrap());
        let error = with_client_key(options, &headers).unwrap_err();
        assert_eq!(error.status(), StatusCode::BAD_REQUEST);
    }
}
