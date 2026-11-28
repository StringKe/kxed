use reqwest::header::{HeaderMap, LOCATION};
use serde_json::Value;

pub(super) fn of(status: u16, headers: &HeaderMap, body: &[u8]) -> Option<String> {
    let parsed: Option<Value> = serde_json::from_slice(body).ok();
    let code = parsed
        .as_ref()
        .and_then(|v| v.get("error"))
        .and_then(Value::as_str);
    if status == 422 {
        if let Some(fields) = parsed
            .as_ref()
            .and_then(|v| v.get("fields"))
            .and_then(Value::as_object)
            .filter(|fields| !fields.is_empty())
        {
            let keys: Vec<&str> = fields.keys().map(String::as_str).collect();
            let details: Vec<String> = fields
                .iter()
                .filter_map(|(key, msgs)| {
                    let first = msgs.as_array()?.first()?.as_str()?;
                    Some(format!("{key}: {first}"))
                })
                .collect();
            return if details.is_empty() {
                Some(format!(
                    "request validation failed on fields [{}]",
                    keys.join(", ")
                ))
            } else {
                Some(format!(
                    "request validation failed on fields [{}] ({})",
                    keys.join(", "),
                    details.join("; ")
                ))
            };
        }
    }
    match (status, code) {
        (400, Some("invalid_json")) => Some(
            "request body is not valid JSON or does not match the expected input shape; use post_json/put_json/patch_json or check field types".to_owned(),
        ),
        (400, Some("invalid_query")) => Some(
            "URL query parameters failed to deserialize; check .query(&params) field names and types".to_owned(),
        ),
        (400, Some("invalid_form")) => Some(
            "form payload failed to deserialize; check .form(&fields) keys and types".to_owned(),
        ),
        (400, Some("invalid_path" | "invalid_request_path")) => Some(
            "URL path segment failed to parse or decode; check path parameter types and percent-encoding".to_owned(),
        ),
        (400, Some("invalid_multipart" | "invalid_body")) => Some(
            "request body or multipart payload is malformed".to_owned(),
        ),
        (400, Some("procedure_not_supported_on_transport")) => Some(
            "this procedure requires WebSocket/SSE or idempotency support unavailable on this transport".to_owned(),
        ),
        (400, _) => Some(
            "request was rejected as 400 Bad Request; check parameter types, headers (e.g. Idempotency-Key) and payload shape".to_owned(),
        ),
        (401, Some("authentication_stale")) => Some(
            "delegated procedure (dispatch/task/resident) exceeded its caller authentication lifetime; sign in freshly before calling".to_owned(),
        ),
        (401, Some("authentication_expired")) => Some(
            "session expired while the stream or request was active".to_owned(),
        ),
        (401, _) => Some(
            "request is unauthenticated; use app.acting_as(..), client.with_token(..), app.session_client() or mark the procedure/route public".to_owned(),
        ),
        (403, Some("csrf_rejected")) => Some(
            "stateless/session CSRF check rejected the request; use app.session_client() or attach a matching Origin header".to_owned(),
        ),
        (403, Some("rpc_cross_site_denied")) => Some(
            "cross-site cookie request to a procedure endpoint was denied; use app.session_client(), attach a matching Origin header or use a Bearer token".to_owned(),
        ),
        (403, Some("auth_password_confirmation_required")) => Some(
            "sudo password confirmation is required; confirm recent auth or pass x-password-confirmation".to_owned(),
        ),
        (403, Some("tenant_required")) => Some(
            "procedure binds a #[tenant] entity without a tenant in context; sign in with a tenant principal or call ctx.system().for_tenant(..)".to_owned(),
        ),
        (403, _) => Some(
            "caller lacks required role, permission or Policy authorization for this resource".to_owned(),
        ),
        (404, None | Some("not_found")) => Some(
            "no route matched this method/path, a Found<Entity> binding found no visible record, or the target /_rpc procedure is marked internal / misspelled".to_owned(),
        ),
        (415, _) => Some(
            "missing or unsupported Content-Type header; use post_json/put_json/patch_json (or .json(&body)) for application/json, or .form(&fields) for form data".to_owned(),
        ),
        (422, Some(err_code)) => Some(format!(
            "unprocessable request (error code: {err_code}); syntax is valid but domain preconditions rejected the input"
        )),
        (422, None) => Some(
            "unprocessable request; syntax is valid but domain preconditions rejected the input".to_owned(),
        ),
        (429, Some("session_busy")) => {
            let retry = headers
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("unknown");
            Some(format!(
                "concurrent requests contended on the same session lock (retry-after: {retry}); serialize session writes or raise session lock wait"
            ))
        }
        (429, _) => {
            let retry = headers
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("unknown");
            Some(format!(
                "rate limit or session lock busy (retry-after: {retry}); advance time with app.clock().travel(..) in tests"
            ))
        }
        (300..=399, _) => headers
            .get(LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(|loc| format!("response redirected to Location {loc:?}")),
        _ => None,
    }
}
