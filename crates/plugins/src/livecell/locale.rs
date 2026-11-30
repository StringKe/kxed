//! 请求侧的 locale 协商与切换 action：接入节点按 `kxed_locale` cookie 与 `Accept-Language` 协商，转发时把结果交给 owner，owner 只按本机可协商集合复核。

use crate::i18n::{I18nConfig, I18nPlugin, LanguageSetup};
use axum::extract::State;
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use kxed_core::plugin::{PluginResult, PluginRun, ProcessLocalProbe};
use kxed_core::Json;
use kxed_livecell::i18n::{cookie_locale, locale_set_cookie};
use kxed_livecell::{LivecellRuntime, Locale, LocaleInputs, NoticeCopy};
use std::sync::Arc;

// `LivecellPlugin` 也读 `i18n.*`：只注册它的应用不算漏注册，两个 owner 都没注册时按配了没人读拒绝。
kxed_core::config_section!(I18nConfig, owners = [crate::livecell::LivecellPlugin]);

/// `i18n.dir` 只有 `I18nPlugin` 读：没注册它时写了这个键，handler 文案会落到页面目录里查不到，按配置错误拒绝。
pub(crate) fn check_unread_dir(probe: &ProcessLocalProbe) -> PluginResult {
    if probe.is_registered::<I18nPlugin>() || !probe.configured("i18n.dir")? {
        return Ok(());
    }
    Err("livecell: i18n.dir is read only by I18nPlugin, which this App does not register; register I18nPlugin to load handler messages from that directory, or remove i18n.dir and give page messages with LivecellPlugin::with_messages".into())
}

/// 没有注册 `I18nPlugin` 时由页面目录补一份 `LanguageSetup`，handler 参数 `RequestLanguage` 因此与页面同一协商、同一目录；
/// 注册了时沿用它的那一份，两边读的是同一组 `i18n.*`。
pub(crate) fn provide_language_setup(ctx: &PluginRun, runtime: &LivecellRuntime) -> PluginResult {
    if ctx.app_state().get::<LanguageSetup>().is_some() {
        return Ok(());
    }
    let catalog = runtime.language(runtime.default_locale()).shared_catalog();
    let setup = LanguageSetup::new(
        runtime.default_locale(),
        runtime.supported_locales(),
        catalog,
    );
    ctx.provide(setup).map(drop)
}

pub(crate) fn negotiate(runtime: &LivecellRuntime, headers: &HeaderMap) -> Locale {
    runtime.negotiate_locale(LocaleInputs {
        path: None,
        cookie: cookie(headers),
        viewer: None,
        accept_language: headers
            .get(ACCEPT_LANGUAGE)
            .and_then(|value| value.to_str().ok()),
    })
}

/// 公共可缓存首屏的 `Vary` 不含 `Cookie`，语言只能按 `Accept-Language` 协商，防止私有 Cookie 污染共享缓存。
pub(crate) fn negotiate_public(runtime: &LivecellRuntime, headers: &HeaderMap) -> Locale {
    runtime.negotiate_locale(LocaleInputs {
        path: None,
        cookie: None,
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
    dir: &'static str,
    /// 浏览器据此选择原地重挂（保留表单态）或整页重新加载。
    remount: bool,
    /// 新语言下 runtime 自建提示的文案；重挂只换 page region，浏览器把它写回 page root。
    notices: NoticeCopy,
}

struct Switch {
    runtime: Arc<LivecellRuntime>,
    secure: bool,
}

/// `POST {endpoint}/locale`：只接受可协商集合里的语言并写入 `kxed_locale` cookie，页面随后重挂或重新加载并按新 cookie 重新协商。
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
        dir: locale.direction().as_str(),
        remount: state.runtime.is_recovery_enabled(),
        notices: NoticeCopy::resolve(&state.runtime.language(locale.clone())),
    };
    let mut response = Json(body).into_response();
    response.headers_mut().insert(SET_COOKIE, cookie);
    response
}

#[cfg(test)]
mod tests {
    use super::switch_route;
    use axum::body::Body;
    use axum::http::{header::CONTENT_TYPE, Request, StatusCode};
    use axum::Router;
    use kxed_livecell::{Catalog, LivecellRuntime, Locale};
    use std::sync::Arc;
    use tower::ServiceExt;

    #[tokio::test]
    async fn switch_locale_response_includes_text_direction() {
        let runtime = Arc::new(LivecellRuntime::default());
        let catalog = Catalog::builder()
            .add_ftl("en", "hello = Hello")
            .and_then(|builder| builder.add_ftl("ar", "hello = مرحبا"))
            .expect("catalog")
            .build();
        runtime
            .i18n(
                catalog,
                Locale::en(),
                vec![Locale::en(), Locale::parse("ar").expect("ar")],
            )
            .expect("install i18n");
        let app = switch_route(Router::new(), "/_livecell", runtime, false);

        for (tag, expected_dir) in [("ar", "rtl"), ("en", "ltr")] {
            let request = Request::post("/_livecell/locale")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(format!(r#"{{"locale":"{tag}"}}"#)))
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(json["locale"], tag);
            assert_eq!(json["dir"], expected_dir);
        }
    }
}
