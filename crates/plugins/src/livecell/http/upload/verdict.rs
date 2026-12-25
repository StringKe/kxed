//! owner 节点对上传授权与提交的回复：取票据号，或把它的拒绝原样交给浏览器。

use super::super::status_with_cookie;
use kxed_core::http::StatusCode;

pub(super) fn owner_verdict(
    http_status: u16,
    body: bytes::Bytes,
) -> kxed_core::http::response::Response {
    if body.is_empty() {
        let status = StatusCode::from_u16(http_status).unwrap_or(StatusCode::BAD_GATEWAY);
        let body = crate::livecell::error_response::error_body(
            status,
            "Livecell upload rejected by the page owner".to_owned(),
            None,
            None,
        );
        return status_with_cookie(http_status, bytes::Bytes::from(body), None);
    }
    status_with_cookie(http_status, body, None)
}

pub(super) fn decode_ticket(body: &[u8]) -> Option<u64> {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()?
        .get("ticket")?
        .as_u64()
}
