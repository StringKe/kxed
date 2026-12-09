//! 统一的 gRPC 状态码与上下文映射底座：供原生 tonic `GrpcRoutes` 与动态 `GrpcProceduresPlugin` 共用，
//! 先按 `CallFailure::class` 区分重试语义，再按 HTTP 状态码映射到标准 gRPC 状态码。

use axum::http::StatusCode;
use kxed_core::{AppErr, CallFailure, FailureClass};

/// 将 [`AppErr`] 映射为标准 gRPC 状态码整数（0..=16），供 tonic `Status` 与自定义 gRPC 帧头共用。
pub fn grpc_code_of(error: &AppErr) -> i32 {
    match error.class() {
        FailureClass::NotExecuted => return 14, // UNAVAILABLE
        // 不用 DEADLINE_EXCEEDED(4)：客户端常把它当超时直接重发，而结果未知的调用要先按 id 查询。
        FailureClass::Indeterminate => return 2, // UNKNOWN
        FailureClass::Settled => {}
    }
    match error.status() {
        StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY => 3, // INVALID_ARGUMENT
        StatusCode::UNAUTHORIZED => 16,                                  // UNAUTHENTICATED
        StatusCode::FORBIDDEN => 7,                                      // PERMISSION_DENIED
        StatusCode::NOT_FOUND => 5,                                      // NOT_FOUND
        StatusCode::CONFLICT => 10,                                      // ABORTED
        StatusCode::PRECONDITION_FAILED => 9,                            // FAILED_PRECONDITION
        StatusCode::PAYLOAD_TOO_LARGE | StatusCode::TOO_MANY_REQUESTS => 8, // RESOURCE_EXHAUSTED
        StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => 4,  // DEADLINE_EXCEEDED
        StatusCode::NOT_IMPLEMENTED => 12,                               // UNIMPLEMENTED
        status if status.is_client_error() => 9,                         // FAILED_PRECONDITION
        _ => 13,                                                         // INTERNAL
    }
}

/// tonic service 里的应用上下文，与 HTTP handler 参数 `AppCtx` 同一结论：state、config 与认证身份都在。
/// 请求没有经过 kxed 的 pipeline 时返回 `Unavailable`，`kxed-error` 为 `request_context_unavailable`。
#[cfg(feature = "grpc")]
pub fn ctx<T>(request: &tonic::Request<T>) -> Result<kxed_core::AppCtx, tonic::Status> {
    kxed_core::AppCtx::from_extensions(request.extensions()).map_err(status)
}

/// 与 HTTP 响应同一份信息：message 原样，code 写进 `kxed-error`，`Retry-After` 写进 `retry-after`，
/// `with_detail` 字段写进 `kxed-<key>`（下划线换成连字符），字段错误按 JSON 写进 `kxed-fields`。
#[cfg(feature = "grpc")]
pub fn status(error: impl Into<AppErr>) -> tonic::Status {
    use tonic::metadata::MetadataMap;

    let error = error.into();
    let mut metadata = MetadataMap::new();
    if let Some(code) = error.code() {
        insert(&mut metadata, "kxed-error", code);
    }
    // 与 HTTP 响应层相同：503 没有显式退避时给 1 秒，避免客户端立即重试放大过载。
    let retry_after = error
        .retry_after()
        .map(|after| after.as_secs())
        .or((error.status() == StatusCode::SERVICE_UNAVAILABLE).then_some(1));
    if let Some(secs) = retry_after {
        insert(&mut metadata, "retry-after", &secs.to_string());
    }
    for (key, value) in error.details() {
        insert(
            &mut metadata,
            &format!("kxed-{}", key.replace('_', "-")),
            value,
        );
    }
    if !error.field_errors().is_empty() {
        insert(&mut metadata, "kxed-fields", &fields_json(&error));
    }
    tonic::Status::with_metadata(
        tonic::Code::from_i32(grpc_code_of(&error)),
        error.to_string(),
        metadata,
    )
}

/// 非 ASCII 或含控制字符的值放不进 ASCII 元数据，改写成同名加 `-bin` 的二进制元数据，不丢弃。
#[cfg(feature = "grpc")]
fn insert(metadata: &mut tonic::metadata::MetadataMap, name: &str, value: &str) {
    use tonic::metadata::{
        AsciiMetadataKey, AsciiMetadataValue, BinaryMetadataKey, BinaryMetadataValue,
    };

    let visible = value.bytes().all(|byte| matches!(byte, b' '..=b'~'));
    let key = AsciiMetadataKey::from_bytes(name.as_bytes());
    if let (true, Ok(key), Ok(ascii)) = (visible, key, AsciiMetadataValue::try_from(value)) {
        metadata.insert(key, ascii);
    } else if let Ok(key) = BinaryMetadataKey::from_bytes(format!("{name}-bin").as_bytes()) {
        metadata.insert_bin(key, BinaryMetadataValue::from_bytes(value.as_bytes()));
    }
}

#[cfg(feature = "grpc")]
fn fields_json(error: &AppErr) -> String {
    let mut fields = serde_json::Map::new();
    for (field, message) in error.field_errors() {
        if let serde_json::Value::Array(messages) = fields
            .entry(field.clone())
            .or_insert_with(|| serde_json::Value::Array(Vec::new()))
        {
            messages.push(serde_json::Value::String(message.clone()));
        }
    }
    serde_json::Value::Object(fields).to_string()
}

#[cfg(all(test, feature = "grpc"))]
mod tests {
    use super::status;
    use axum::http::StatusCode;
    use kxed_core::{AppErr, CallFailure, FailureClass};
    use std::time::Duration;
    use tonic::Code;

    fn ascii(status: &tonic::Status, key: &str) -> Option<String> {
        status
            .metadata()
            .get(key)
            .map(|value| value.to_str().unwrap().to_owned())
    }

    #[derive(Debug)]
    struct Classified(FailureClass);

    impl std::fmt::Display for Classified {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(formatter, "{:?}", self.0)
        }
    }

    impl std::error::Error for Classified {}

    impl CallFailure for Classified {
        fn code(&self) -> &'static str {
            "rpc_failed"
        }

        fn class(&self) -> FailureClass {
            self.0
        }
    }

    #[test]
    fn settled_errors_map_by_http_status() {
        let cases = [
            (AppErr::bad_request("bad"), Code::InvalidArgument),
            (AppErr::unprocessable("rejected"), Code::InvalidArgument),
            (AppErr::unauthorized(), Code::Unauthenticated),
            (AppErr::forbidden(), Code::PermissionDenied),
            (AppErr::not_found(), Code::NotFound),
            (AppErr::conflict("paid"), Code::Aborted),
            (
                AppErr::new(StatusCode::PAYLOAD_TOO_LARGE, "big"),
                Code::ResourceExhausted,
            ),
            (
                AppErr::new(StatusCode::TOO_MANY_REQUESTS, "slow down"),
                Code::ResourceExhausted,
            ),
            (
                AppErr::new(StatusCode::GONE, "gone"),
                Code::FailedPrecondition,
            ),
            (
                AppErr::new(StatusCode::NOT_IMPLEMENTED, "later")
                    .with_failure(&Classified(FailureClass::Settled)),
                Code::Unimplemented,
            ),
            (
                AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "corrupt")
                    .with_failure(&Classified(FailureClass::Settled)),
                Code::Internal,
            ),
        ];
        for (error, expected) in cases {
            let message = error.to_string();
            let status = status(error);
            assert_eq!(status.code(), expected, "{status:?}");
            assert_eq!(status.message(), message);
        }
    }

    #[test]
    fn retry_semantics_decide_unavailable_and_unknown() {
        let unavailable = status(AppErr::authentication_unavailable());
        assert_eq!(unavailable.code(), Code::Unavailable);
        assert_eq!(ascii(&unavailable, "retry-after").as_deref(), Some("1"));
        assert_eq!(
            ascii(&unavailable, "kxed-error").as_deref(),
            Some("authentication_unavailable")
        );

        let unknown = AppErr::new(
            StatusCode::GATEWAY_TIMEOUT,
            "task commit outcome is unknown",
        )
        .with_code("task_commit_unknown")
        .with_detail("task_id", "t-42");
        let unknown = status(unknown);
        assert_eq!(unknown.code(), Code::Unknown);
        assert_eq!(ascii(&unknown, "kxed-task-id").as_deref(), Some("t-42"));
        assert_eq!(ascii(&unknown, "retry-after"), None);

        let recorded = AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
            .with_failure(&Classified(FailureClass::Indeterminate));
        assert_eq!(status(recorded).code(), Code::Unknown);
        assert_eq!(status(AppErr::internal("db down")).code(), Code::Unknown);
        let recorded = AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "busy")
            .with_failure(&Classified(FailureClass::NotExecuted));
        assert_eq!(status(recorded).code(), Code::Unavailable);
    }

    #[test]
    fn explicit_retry_after_details_and_fields_reach_the_metadata() {
        let error = AppErr::new(StatusCode::TOO_MANY_REQUESTS, "slow down")
            .with_code("rate_limited")
            .with_retry_after(Duration::from_millis(2500))
            .with_detail("quota", "export")
            .with_detail("owner", "Zoë")
            .with_field_error("email", "is taken")
            .with_field_error("email", "is too long");
        let status = status(error);
        assert_eq!(ascii(&status, "retry-after").as_deref(), Some("3"));
        assert_eq!(ascii(&status, "kxed-quota").as_deref(), Some("export"));
        assert_eq!(ascii(&status, "kxed-owner"), None);
        let owner = status.metadata().get_bin("kxed-owner-bin").unwrap();
        assert_eq!(owner.to_bytes().unwrap().as_ref(), "Zoë".as_bytes());
        let fields: serde_json::Value =
            serde_json::from_str(&ascii(&status, "kxed-fields").unwrap()).unwrap();
        assert_eq!(
            fields,
            serde_json::json!({"email": ["is taken", "is too long"]})
        );
    }

    #[test]
    fn capability_errors_convert_through_their_app_err() {
        let failed: Result<(), std::io::Error> = Err(std::io::Error::other("/var/db"));
        let status = failed.map_err(status).unwrap_err();
        assert_eq!(status.code(), Code::Unknown);
        assert_eq!(status.message(), "internal error");
    }
}
