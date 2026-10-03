use kxed::axum::http::{HeaderMap, HeaderName, StatusCode};
use kxed::axum::response::{IntoResponse, Response};
use kxed::prelude::*;
use kxed::{IdempotencyKey, TaskId, TaskSubmitError};

const IDEMPOTENCY_KEY: HeaderName = HeaderName::from_static("idempotency-key");

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
struct CommitUnknownResponse {
    error: &'static str,
    task_id: String,
}

/// 提交确认丢失时 Task 可能已经接纳：回 504 并带上 TaskId，不给可重试的 503，
/// 客户端先按 TaskId 查询，或用原 `Idempotency-Key` 重提，不会产生第二个 Task。
pub(super) enum SubmitErr {
    App(AppErr),
    CommitUnknown(TaskId),
}

impl From<AppErr> for SubmitErr {
    fn from(error: AppErr) -> Self {
        Self::App(error)
    }
}

impl IntoResponse for SubmitErr {
    fn into_response(self) -> Response {
        match self {
            Self::App(error) => error.into_response(),
            Self::CommitUnknown(id) => (
                StatusCode::GATEWAY_TIMEOUT,
                Json(CommitUnknownResponse {
                    error: "commit_unknown",
                    task_id: id.to_string(),
                }),
            )
                .into_response(),
        }
    }
}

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

/// 状态码沿用框架的 `AppErr::from`；提交结局未知时回带 TaskId 的 504 正文，压测工具按它对账。
pub(super) fn submit_error(error: TaskSubmitError) -> SubmitErr {
    match error.commit_unknown_id() {
        Some(id) => SubmitErr::CommitUnknown(id),
        None => AppErr::from(error).into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed::axum::http::header::RETRY_AFTER;
    use kxed::task_storage::TaskStoreError;

    #[test]
    fn an_unknown_commit_names_the_task_and_is_not_a_retryable_503() {
        let id = TaskId::from_bytes([7; 16]);
        let error = submit_error(TaskSubmitError::Storage(TaskStoreError::CommitUnknown(id)));
        assert!(matches!(error, SubmitErr::CommitUnknown(found) if found == id));
        let response = error.into_response();
        assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
        assert!(response.headers().get(RETRY_AFTER).is_none());

        let unavailable = submit_error(TaskSubmitError::Storage(TaskStoreError::Unavailable));
        let response = unavailable.into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(response.headers().get(RETRY_AFTER).is_some());
    }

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
