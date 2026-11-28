use axum::http::{HeaderMap, HeaderValue, StatusCode};
use bytes::Bytes;
use kxed_core::{AppErr, CallFailure, FailureClass};

const TRAILER: &str = "grpc-status";

pub(super) fn ok_trailers() -> HeaderMap {
    let mut trailers = HeaderMap::new();
    trailers.insert(TRAILER, HeaderValue::from_static("0"));
    trailers
}

pub(super) fn error_trailers(error: &AppErr) -> HeaderMap {
    let mut trailers = HeaderMap::new();
    write_error_headers(&mut trailers, error);
    trailers
}

pub(super) fn write_error_headers(headers: &mut HeaderMap, error: &AppErr) {
    headers.insert(TRAILER, code_value(error));
    headers.insert(
        "grpc-message",
        HeaderValue::from_str(&percent_encode(&error.to_string()))
            .unwrap_or_else(|_| HeaderValue::from_static("")),
    );
    if let Some(code) = error.code().and_then(|c| HeaderValue::from_str(c).ok()) {
        headers.insert("kxed-error", code);
    }
}

/// 封装 5 字节帧头：1 字节压缩标志（固定 0）加 4 字节大端长度。
pub(super) fn envelope(payload: &[u8]) -> Bytes {
    let mut bytes = Vec::with_capacity(5 + payload.len());
    bytes.push(0);
    bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    bytes.extend_from_slice(payload);
    Bytes::from(bytes)
}

pub(super) fn unframe(body: &Bytes) -> Result<Bytes, AppErr> {
    if body.len() < 5 {
        return Err(AppErr::bad_request(
            "the gRPC frame is shorter than its header",
        ));
    }
    if body[0] != 0 {
        return Err(AppErr::bad_request(
            "compressed gRPC frames are not supported",
        ));
    }
    let length = u32::from_be_bytes([body[1], body[2], body[3], body[4]]) as usize;
    if body.len() < 5 + length {
        return Err(AppErr::bad_request(
            "the gRPC frame is shorter than its length",
        ));
    }
    Ok(body.slice(5..5 + length))
}

fn code_value(error: &AppErr) -> HeaderValue {
    HeaderValue::from_str(&code_of(error).to_string())
        .unwrap_or_else(|_| HeaderValue::from_static("13"))
}

/// 与 `kxed::grpc::status` 对齐：先按重发分类映射，再按 HTTP 状态码映射 gRPC 状态码。
fn code_of(error: &AppErr) -> u32 {
    match error.class() {
        FailureClass::NotExecuted => return 14,
        FailureClass::Indeterminate => return 2,
        FailureClass::Settled => {}
    }
    match error.status() {
        StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY => 3,
        StatusCode::UNAUTHORIZED => 16,
        StatusCode::FORBIDDEN => 7,
        StatusCode::NOT_FOUND => 5,
        StatusCode::CONFLICT => 10,
        StatusCode::PRECONDITION_FAILED => 9,
        StatusCode::PAYLOAD_TOO_LARGE | StatusCode::TOO_MANY_REQUESTS => 8,
        StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => 4,
        StatusCode::NOT_IMPLEMENTED => 12,
        status if status.is_client_error() => 9,
        _ => 13,
    }
}

/// `grpc-message` 仅放可打印 ASCII，其余字节按 `%XX` 百分号编码。
fn percent_encode(message: &str) -> String {
    let mut encoded = String::with_capacity(message.len());
    for byte in message.bytes() {
        match byte {
            b' '..=b'~' => encoded.push(byte as char),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}
