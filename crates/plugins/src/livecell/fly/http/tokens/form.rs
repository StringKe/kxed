use axum::body::Bytes;
use axum::http::{header, HeaderMap, StatusCode};
use percent_encoding::percent_decode_str;

pub(super) struct IssueForm {
    pub csrf: String,
    pub name: String,
    pub abilities: Vec<String>,
    pub expires_in_days: Option<u32>,
    pub return_to: Option<String>,
}

pub(super) struct RevokeForm {
    pub csrf: String,
    pub token_id: String,
    pub return_to: Option<String>,
}

pub(super) fn parse_issue_form(headers: &HeaderMap, body: &Bytes) -> Result<IssueForm, StatusCode> {
    check_form_content_type(headers)?;
    let mut csrf = None;
    let mut name = String::new();
    let mut abilities = Vec::new();
    let mut expires_in_days = None;
    let mut return_to = None;
    for (key, value) in parse_urlencoded(body)? {
        match key.as_str() {
            "csrf" => csrf = Some(value),
            "name" => name = value,
            "abilities" => abilities.push(value),
            "expires_in_days" => expires_in_days = value.trim().parse::<u32>().ok(),
            "return_to" => return_to = Some(value),
            _ => return Err(StatusCode::UNPROCESSABLE_ENTITY),
        }
    }
    let csrf = csrf.ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    Ok(IssueForm {
        csrf,
        name,
        abilities,
        expires_in_days,
        return_to,
    })
}

pub(super) fn parse_revoke_form(
    headers: &HeaderMap,
    body: &Bytes,
) -> Result<RevokeForm, StatusCode> {
    check_form_content_type(headers)?;
    let mut csrf = None;
    let mut token_id = String::new();
    let mut return_to = None;
    for (key, value) in parse_urlencoded(body)? {
        match key.as_str() {
            "csrf" => csrf = Some(value),
            "token_id" => token_id = value,
            "return_to" => return_to = Some(value),
            _ => return Err(StatusCode::UNPROCESSABLE_ENTITY),
        }
    }
    let csrf = csrf.ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    Ok(RevokeForm {
        csrf,
        token_id,
        return_to,
    })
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
