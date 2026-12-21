use axum::http::{HeaderMap, HeaderValue};
use bytes::Bytes;
use kxed_core::AppErr;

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
    let retry_after = error
        .retry_after()
        .map(|after| after.as_secs())
        .or((error.status() == axum::http::StatusCode::SERVICE_UNAVAILABLE).then_some(1));
    if let Some(secs) = retry_after {
        if let Ok(val) = HeaderValue::from_str(&secs.to_string()) {
            headers.insert("retry-after", val);
        }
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
    HeaderValue::from_str(&crate::rpc::grpc::status::grpc_code_of(error).to_string())
        .unwrap_or_else(|_| HeaderValue::from_static("13"))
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
