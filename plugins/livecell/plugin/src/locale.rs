//! 请求侧的 locale 协商与切换 action。接入节点按 `kxed_locale` cookie、Viewer 偏好与
//! `Accept-Language` 协商，转发时把结果交给 owner，owner 只按本机可协商集合复核。

use axum::extract::{Json, State};
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use kxed_livecell::{LivecellRuntime, Locale, LocaleInputs, Viewer, LOCALE_COOKIE};
use std::sync::Arc;

/// 一年：语言是长期偏好，不随会话结束。
const LOCALE_COOKIE_MAX_AGE: u64 = 365 * 24 * 60 * 60;

pub(crate) fn negotiate(runtime: &LivecellRuntime, headers: &HeaderMap, viewer: &Viewer) -> Locale {
    let preferred = viewer.preferred_locale();
    runtime.negotiate_locale(LocaleInputs {
        cookie: cookie(headers),
        viewer: preferred.as_deref(),
        accept_language: headers
            .get(ACCEPT_LANGUAGE)
            .and_then(|value| value.to_str().ok()),
    })
}

/// 接入节点协商出的标签：解析失败或不在本机集合里时回到默认值，mount 时再按集合复核。
pub(crate) fn from_wire(runtime: &LivecellRuntime, tag: Option<&str>) -> Locale {
    tag.and_then(|tag| Locale::parse(tag).ok())
        .unwrap_or_else(|| runtime.default_locale())
}

fn cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|header| header.split(';'))
        .filter_map(|part| part.trim().split_once('='))
        .find_map(|(name, value)| (name == LOCALE_COOKIE).then_some(value))
}

#[derive(serde::Deserialize)]
struct SwitchRequest {
    locale: String,
}

#[derive(serde::Serialize)]
struct Switched {
    locale: String,
    /// 浏览器据此选择原地重挂（保留表单态）或整页重新加载。
    remount: bool,
}

struct Switch {
    runtime: Arc<LivecellRuntime>,
    secure: bool,
}

/// `POST {endpoint}/locale`：只接受可协商集合里的语言，写入 `kxed_locale` cookie，
/// 页面随后重挂或重新加载，按新 cookie 重新协商。
pub(crate) fn switch_route(
    router: Router,
    endpoint: &str,
    runtime: Arc<LivecellRuntime>,
    secure: bool,
) -> Router {
    let path = format!("{}/locale", endpoint.trim_end_matches('/'));
    let state = Arc::new(Switch { runtime, secure });
    router.route(&path, post(switch).with_state(state))
}

async fn switch(State(state): State<Arc<Switch>>, Json(request): Json<SwitchRequest>) -> Response {
    let Ok(locale) = Locale::parse(&request.locale) else {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    };
    if !state.runtime.supported_locales().contains(&locale) {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    }
    let secure = if state.secure { "; Secure" } else { "" };
    let cookie = format!(
        "{LOCALE_COOKIE}={locale}; Path=/; Max-Age={LOCALE_COOKIE_MAX_AGE}; HttpOnly; SameSite=Lax{secure}"
    );
    let Ok(cookie) = HeaderValue::from_str(&cookie) else {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    };
    let body = Switched {
        locale: locale.to_string(),
        remount: state.runtime.recovery_enabled(),
    };
    let mut response = Json(body).into_response();
    response.headers_mut().insert(SET_COOKIE, cookie);
    response
}
