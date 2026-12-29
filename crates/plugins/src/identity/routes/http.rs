//! 身份 HTTP 响应封装、多 Realm 独立 Cookie 编解码与统一 `AppErr` 错误响应。

use crate::identity::compat::UtcTimestamp;
use crate::identity::config::{CookiePolicy, CookieSameSite, SessionTransport};
use crate::identity::error::IdentityError;
use crate::identity::factors::OAuthLoginCsrfCookie;
use crate::identity::hooks::RiskCtx;
use crate::identity::model::RequiredAction;
use crate::identity::routes::dto::{AuthSessionResponse, LoginChallengeResponse};
use crate::identity::service::IdentityHandle;
use crate::identity::types::{IssuedSession, LoginOutcome};
use kxed_core::http::extract::Json;
use kxed_core::http::header::{
    AUTHORIZATION, CACHE_CONTROL, COOKIE, RETRY_AFTER, SET_COOKIE, USER_AGENT,
};
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use kxed_core::{AppErr, ExposeSecret};
use serde::Serialize;
use serde_json::json;

/// 附加强制防缓存响应头（`Cache-Control: private, no-store`）的 JSON 构造器。
pub(crate) fn no_store_json<T: Serialize>(status: StatusCode, payload: T) -> Response {
    let mut response = (status, Json(payload)).into_response();
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    response
}

/// 将已签发会话封装为公开 DTO 响应，按当前 Realm 传输策略附带独立 Cookie。
pub(crate) fn issued_session_response(
    handle: &IdentityHandle,
    issued: &IssuedSession,
    status: StatusCode,
) -> Response {
    let policy = handle.session_policy_for_realm(&issued.user.realm_id);
    let wants_cookie = matches!(
        policy.web.transport,
        SessionTransport::Cookie | SessionTransport::CookieOrBearer
    );
    let body = AuthSessionResponse {
        user: issued.user.to_view(),
        session: issued.session.to_view(Some(issued.session.id)),
        access_token: (policy.web.transport != SessionTransport::Cookie)
            .then(|| issued.raw_token.expose_secret().to_owned()),
    };
    let mut response = no_store_json(status, body);
    if wants_cookie {
        let now = UtcTimestamp::now();
        let max_age = (issued.session.expires_at.as_unix_secs() - now.as_unix_secs()).max(1) as u64;
        let cookie = format_session_cookie(
            &policy.web.cookie,
            &issued.user.realm_id,
            issued.raw_token.expose_secret(),
            max_age,
        );
        if let Ok(val) = HeaderValue::from_str(&cookie) {
            response.headers_mut().append(SET_COOKIE, val);
        }
    }
    response
}

/// 登录结果的统一响应：已签发会话，或还要完成必做动作的半认证挑战。
pub(crate) fn login_outcome_response(handle: &IdentityHandle, outcome: LoginOutcome) -> Response {
    match outcome {
        LoginOutcome::Authenticated(issued) => {
            issued_session_response(handle, &issued, StatusCode::OK)
        }
        LoginOutcome::Challenge {
            challenge_token,
            user_id,
            required_actions,
        } => no_store_json(
            StatusCode::OK,
            LoginChallengeResponse {
                status: "challenge_required",
                challenge_token,
                user_id,
                required_actions: required_actions.iter().map(RequiredAction::code).collect(),
            },
        ),
    }
}

/// 从 `Cookie` 请求头按名称提取单个 Cookie 值（多 Realm 隔离）。
pub(crate) fn extract_cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|raw| raw.split(';'))
        .find_map(|pair| {
            let (k, v) = pair.trim().split_once('=')?;
            (k.trim() == name && !v.trim().is_empty()).then(|| v.trim().to_owned())
        })
}

/// 生成仅针对指定 Realm 独立 Cookie 名的 `Set-Cookie` 头，不操作其他 Realm 或共享 session。
pub(crate) fn format_session_cookie(
    policy: &CookiePolicy,
    realm_id: &str,
    raw_token: &str,
    max_age_secs: u64,
) -> String {
    format_cookie_attrs(
        &policy.cookie_name_for_realm(realm_id),
        raw_token,
        max_age_secs,
        policy,
    )
}

/// 生成仅清除指定 Realm 会话 Cookie 的 `Set-Cookie`（`Max-Age=0`）。
pub(crate) fn format_clear_session_cookie(policy: &CookiePolicy, realm_id: &str) -> String {
    format_cookie_attrs(&policy.cookie_name_for_realm(realm_id), "", 0, policy)
}

/// 生成 OAuth 发起登录时写入浏览器的 HttpOnly 一次性 Login CSRF Cookie 头。
pub(crate) fn format_login_csrf_cookie(
    cookie: &OAuthLoginCsrfCookie,
    base: &CookiePolicy,
) -> String {
    let mut p = base.clone();
    p.http_only = true;
    format_cookie_attrs(&cookie.name, &cookie.value, cookie.max_age_secs, &p)
}

/// 清除一次性 OAuth Login CSRF Cookie。
pub(crate) fn format_clear_login_csrf_cookie(name: &str, base: &CookiePolicy) -> String {
    let mut p = base.clone();
    p.http_only = true;
    format_cookie_attrs(name, "", 0, &p)
}

fn format_cookie_attrs(
    name: &str,
    value: &str,
    max_age_secs: u64,
    policy: &CookiePolicy,
) -> String {
    let same_site = match policy.same_site {
        CookieSameSite::Strict => "Strict",
        CookieSameSite::Lax => "Lax",
        CookieSameSite::None => "None",
    };
    let mut out = format!(
        "{name}={value}; Path={}; Max-Age={max_age_secs}; SameSite={same_site}",
        policy.path
    );
    if let Some(ref d) = policy.domain {
        out.push_str(&format!("; Domain={d}"));
    }
    if policy.http_only {
        out.push_str("; HttpOnly");
    }
    if policy.secure {
        out.push_str("; Secure");
    }
    if policy.partitioned {
        out.push_str("; Partitioned");
    }
    out
}

/// 将 [`IdentityError`] 转为统一 `AppErr` JSON 响应，强制 `Cache-Control: private, no-store` 与 503 `Retry-After: 1`。
pub(crate) fn identity_error_response(error: IdentityError) -> Response {
    let (i18n_key, i18n_args) = (error.i18n_key(), error.i18n_args());
    let retry_after = match &error {
        IdentityError::AuthenticationUnavailable(_) => Some("1".to_owned()),
        IdentityError::RateLimited { retry_after_secs } => {
            Some((*retry_after_secs).max(1).to_string())
        }
        _ => None,
    };
    let app_err = AppErr::from(error);
    let status = StatusCode::from_u16(app_err.status().as_u16())
        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let body = json!({
        "error": {
            "code": app_err.code().unwrap_or("internal_error"),
            "message": app_err.to_string(),
            "i18n_key": i18n_key,
            "i18n_args": i18n_args,
        }
    });
    let mut response = (status, Json(body)).into_response();
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    if let Some(val) = retry_after.and_then(|s| HeaderValue::from_str(&s).ok()) {
        response.headers_mut().insert(RETRY_AFTER, val);
    }
    response
}

pub(crate) fn extract_bearer_strict(headers: &HeaderMap) -> Result<Option<String>, IdentityError> {
    let Some(raw) = headers.get(AUTHORIZATION) else {
        return Ok(None);
    };
    let text = raw
        .to_str()
        .map_err(|_| IdentityError::Unauthenticated("invalid authorization header".to_owned()))?
        .trim();
    if text.len() < 6 || !text[..6].eq_ignore_ascii_case("bearer") {
        return Ok(None);
    }
    let rest = &text[6..];
    if rest.is_empty() || !rest.starts_with(char::is_whitespace) {
        return Err(IdentityError::Unauthenticated(
            "malformed bearer header".to_owned(),
        ));
    }
    let token = rest.trim();
    if token.is_empty() || token.chars().any(char::is_whitespace) {
        return Err(IdentityError::Unauthenticated(
            "malformed bearer token".to_owned(),
        ));
    }
    Ok(Some(token.to_owned()))
}

pub(crate) fn risk_from_headers(
    realm_id: &str,
    headers: &HeaderMap,
    captcha_token: Option<String>,
) -> RiskCtx {
    RiskCtx {
        realm_id: realm_id.to_owned(),
        client_ip: None,
        user_agent: header_str(headers, USER_AGENT),
        device_id: headers
            .get("x-device-id")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned),
        identity_type: None,
        identifier_key: None,
        user_id: None,
        captcha_token,
    }
}

pub(crate) fn header_str(headers: &HeaderMap, name: HeaderName) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
}

pub(crate) fn normalize_prefix(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        String::new()
    } else if trimmed.starts_with('/') {
        trimmed.to_owned()
    } else {
        format!("/{trimmed}")
    }
}

pub(crate) fn join_prefix(prefix: &str, tail: &str) -> String {
    if prefix.is_empty() || prefix == "/" {
        tail.to_owned()
    } else {
        format!("{prefix}{tail}")
    }
}
