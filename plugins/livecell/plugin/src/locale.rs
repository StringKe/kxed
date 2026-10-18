//! 请求侧的 locale 协商与切换 action。接入节点按 `kxed_locale` cookie 与 `Accept-Language`
//! 协商，转发时把结果交给 owner，owner 只按本机可协商集合复核。

use axum::extract::{FromRequestParts, State};
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use kxed_core::{AppCtx, AppErr, Json};
use kxed_livecell::i18n::{cookie_locale, locale_set_cookie};
use kxed_livecell::{
    Catalog, Language, LivecellRuntime, Locale, LocaleInputs, NoticeCopy, PageLanguage,
};
use std::sync::Arc;

/// handler 参数：与 Livecell 页面同一协商出的界面语言，带应用目录，取文案时直接传 `&language`。
/// 协商按 `kxed_locale` cookie 与 `Accept-Language` 在 `livecell.i18n.supported` 里进行；没有安装 `LivecellPlugin` 时 500、code `state_not_registered`。
#[derive(Clone, Debug)]
pub struct RequestLanguage(Language);

impl RequestLanguage {
    pub fn locale(&self) -> &Locale {
        self.0.locale()
    }

    pub fn language(&self) -> &Language {
        &self.0
    }

    pub fn into_language(self) -> Language {
        self.0
    }
}

impl PageLanguage for RequestLanguage {
    fn locale(&self) -> &Locale {
        self.0.locale()
    }

    fn catalog(&self) -> Option<&Catalog> {
        self.0.catalog()
    }
}

impl<S: Send + Sync> FromRequestParts<S> for RequestLanguage {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let runtime = AppCtx::from_request_parts(parts, state)
            .await?
            .require_state::<LivecellRuntime>()?;
        Ok(Self(runtime.language(negotiate(&runtime, &parts.headers))))
    }
}

pub(crate) fn negotiate(runtime: &LivecellRuntime, headers: &HeaderMap) -> Locale {
    runtime.negotiate_locale(LocaleInputs {
        cookie: cookie(headers),
        viewer: None,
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
        .find_map(cookie_locale)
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
    /// 新语言下 runtime 自建提示的文案；重挂只换 page region，浏览器把它写回 page root。
    notices: NoticeCopy,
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
    let Ok(cookie) = HeaderValue::from_str(&locale_set_cookie(&locale, state.secure)) else {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    };
    let body = Switched {
        locale: locale.to_string(),
        remount: state.runtime.is_recovery_enabled(),
        notices: NoticeCopy::resolve(&state.runtime.language(locale.clone())),
    };
    let mut response = Json(body).into_response();
    response.headers_mut().insert(SET_COOKIE, cookie);
    response
}
