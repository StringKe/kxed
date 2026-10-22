//! tonic service 的接入：`GrpcRoutes` 挂进应用路由表，`ctx` 取 `AppCtx`，`status` 把 `AppErr` 与能力错误转成 `tonic::Status`。
//! 映射表与元数据键见 `docs/guide/15-tls-grpc.md`。

mod routes;

pub use routes::GrpcRoutes;

use crate::{AppCtx, AppErr, CallFailure};
use axum::http::StatusCode;
use kxed_core::FailureClass;
use tonic::metadata::{
    AsciiMetadataKey, AsciiMetadataValue, BinaryMetadataKey, BinaryMetadataValue, MetadataMap,
};
use tonic::{Code, Status};

/// tonic service 里的应用上下文，与 HTTP handler 参数 `AppCtx` 同一结论：state、config 与认证身份都在。
/// 请求没有经过 kxed 的 pipeline 时返回 `Unavailable`，`kxed-error` 为 `request_context_unavailable`。
/// ```
/// let request = tonic::Request::new(());
/// let status = kxed::grpc::ctx(&request).unwrap_err();
/// assert_eq!(status.code(), tonic::Code::Unavailable);
/// let code = status.metadata().get("kxed-error").unwrap().to_str().unwrap();
/// assert_eq!(code, "request_context_unavailable");
/// ```
pub fn ctx<T>(request: &tonic::Request<T>) -> Result<AppCtx, Status> {
    AppCtx::from_extensions(request.extensions()).map_err(status)
}

/// 与 HTTP 响应同一份信息：message 原样，code 写进 `kxed-error`，`Retry-After` 写进 `retry-after`，
/// `with_detail` 字段写进 `kxed-<key>`（下划线换成连字符），字段错误按 JSON 写进 `kxed-fields`。
/// ```
/// use kxed::prelude::{AppErr, StatusCode};
///
/// let status = kxed::grpc::status(AppErr::new(StatusCode::NOT_FOUND, "order o-42").with_code("order_missing"));
/// assert_eq!(status.code(), tonic::Code::NotFound);
/// let code = status.metadata().get("kxed-error").unwrap().to_str().unwrap();
/// assert_eq!(code, "order_missing");
/// ```
pub fn status(error: impl Into<AppErr>) -> Status {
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
    Status::with_metadata(code_of(&error), error.to_string(), metadata)
}

/// 先按重发语义分流，客户端只看 gRPC code 就能决定能否重发；结局已定的再按 HTTP 状态取最接近的 code。
fn code_of(error: &AppErr) -> Code {
    match error.class() {
        FailureClass::NotExecuted => return Code::Unavailable,
        // 不用 DEADLINE_EXCEEDED：客户端常把它当超时直接重发，而结果未知的调用要先按 id 查询。
        FailureClass::Indeterminate => return Code::Unknown,
        FailureClass::Settled => {}
    }
    match error.status() {
        StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY => Code::InvalidArgument,
        StatusCode::UNAUTHORIZED => Code::Unauthenticated,
        StatusCode::FORBIDDEN => Code::PermissionDenied,
        StatusCode::NOT_FOUND => Code::NotFound,
        StatusCode::CONFLICT => Code::Aborted,
        StatusCode::PRECONDITION_FAILED => Code::FailedPrecondition,
        StatusCode::PAYLOAD_TOO_LARGE | StatusCode::TOO_MANY_REQUESTS => Code::ResourceExhausted,
        StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => Code::DeadlineExceeded,
        StatusCode::NOT_IMPLEMENTED => Code::Unimplemented,
        status if status.is_client_error() => Code::FailedPrecondition,
        _ => Code::Internal,
    }
}

/// 非 ASCII 或含控制字符的值放不进 ASCII 元数据，改写成同名加 `-bin` 的二进制元数据，不丢弃。
fn insert(metadata: &mut MetadataMap, name: &str, value: &str) {
    let visible = value.bytes().all(|byte| matches!(byte, b' '..=b'~'));
    let key = AsciiMetadataKey::from_bytes(name.as_bytes());
    if let (true, Ok(key), Ok(ascii)) = (visible, key, AsciiMetadataValue::try_from(value)) {
        metadata.insert(key, ascii);
    } else if let Ok(key) = BinaryMetadataKey::from_bytes(format!("{name}-bin").as_bytes()) {
        metadata.insert_bin(key, BinaryMetadataValue::from_bytes(value.as_bytes()));
    }
}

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

#[cfg(test)]
mod tests;
