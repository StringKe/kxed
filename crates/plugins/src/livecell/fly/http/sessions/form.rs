use axum::body::Bytes;
use axum::http::{header, HeaderMap, StatusCode};
use percent_encoding::percent_decode_str;

pub(super) struct RevokeSessionForm {
    pub csrf: String,
    pub session_id: String,
    pub return_to: Option<String>,
}

pub(super) struct RevokeOthersForm {
    pub csrf: String,
    pub return_to: Option<String>,
}

pub(super) fn parse_revoke_form(
    headers: &HeaderMap,
    body: &Bytes,
) -> Result<RevokeSessionForm, StatusCode> {
    check_form_content_type(headers)?;
    let mut csrf = None;
    let mut session_id = String::new();
    let mut return_to = None;
    for (key, value) in parse_urlencoded(body)? {
        match key.as_str() {
            "csrf" => csrf = Some(value),
            "session_id" => session_id = value,
            "return_to" => return_to = Some(value),
            _ => return Err(StatusCode::UNPROCESSABLE_ENTITY),
        }
    }
    let csrf = csrf.ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    Ok(RevokeSessionForm {
        csrf,
        session_id,
        return_to,
    })
}

pub(super) fn parse_revoke_others_form(
    headers: &HeaderMap,
    body: &Bytes,
) -> Result<RevokeOthersForm, StatusCode> {
    check_form_content_type(headers)?;
    let mut csrf = None;
    let mut return_to = None;
    for (key, value) in parse_urlencoded(body)? {
        match key.as_str() {
            "csrf" => csrf = Some(value),
            "return_to" => return_to = Some(value),
            _ => return Err(StatusCode::UNPROCESSABLE_ENTITY),
        }
    }
    let csrf = csrf.ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    Ok(RevokeOthersForm { csrf, return_to })
}

fn check_form_content_type(headers: &HeaderMap) -> Result<(), StatusCode> {
    let valid = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|mime| {
            mime.split(';').next().is_some_and(|head| {
                head.trim()
                    .eq_ignore_ascii_case("application/x-www-form-urlencoded")
            })
        });
    valid
        .then_some(())
        .ok_or(StatusCode::UNSUPPORTED_MEDIA_TYPE)
}

fn parse_urlencoded(body: &Bytes) -> Result<Vec<(String, String)>, StatusCode> {
    let raw = std::str::from_utf8(body).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    let mut pairs = Vec::new();
    for pair in raw.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        pairs.push((decode_form_component(key)?, decode_form_component(value)?));
    }
    Ok(pairs)
}

fn decode_form_component(raw: &str) -> Result<String, StatusCode> {
    let replaced = raw.replace('+', " ");
    percent_decode_str(&replaced)
        .decode_utf8()
        .map(|decoded| decoded.into_owned())
        .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)
}
