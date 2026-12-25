//! 请求侧的 locale 协商与切换 action：接入节点按 `kxed_locale` cookie 与 `Accept-Language` 协商，转发时把结果交给 owner，owner 只按本机可协商集合复核。

use crate::i18n::{
    I18nConfig, I18nPlugin, LanguageSetup, LocaleNegotiation, configured_cookie as cookie,
    resolve_cookie_name,
};
use kxed_core::crypto::AppConfig;
use kxed_core::http::Router;
use kxed_core::http::extract::State;
use kxed_core::http::header::{ACCEPT_LANGUAGE, SET_COOKIE};
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::router::post;
use kxed_core::http::{HeaderMap, HeaderValue};
use kxed_core::plugin::{PluginResult, PluginRun, ProcessLocalProbe};
use kxed_core::{AppErr, Json};
use kxed_livecell::i18n::{LOCALE_COOKIE, locale_set_cookie_named};
use kxed_livecell::{LivecellRuntime, Locale, LocaleInputs, NoticeCopy};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

// `LivecellPlugin` 也读 `i18n.*`：只注册它的应用不算漏注册，两个 owner 都没注册时按配了没人读拒绝。
kxed_core::config_section!(I18nConfig, owners = [crate::livecell::LivecellPlugin]);

/// `i18n.dir` 只有 `I18nPlugin` 读：没注册它时写了这个键，handler 文案会落到页面目录里查不到，按配置错误拒绝。
pub(crate) fn check_unread_dir(probe: &ProcessLocalProbe) -> PluginResult {
    if probe.has_capability::<crate::i18n::I18nCapability>()
        || probe.is_registered::<I18nPlugin>()
        || !probe.configured("i18n.dir")?
    {
        return Ok(());
    }
    Err("livecell: i18n.dir is read only by I18nPlugin, which this App does not register; register I18nPlugin to load handler messages from that directory, or remove i18n.dir and give page messages with LivecellPlugin::with_messages".into())
}

fn negotiation_store() -> &'static RwLock<HashMap<usize, LocaleNegotiation>> {
    static STORE: OnceLock<RwLock<HashMap<usize, LocaleNegotiation>>> = OnceLock::new();
    STORE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn runtime_key(runtime: &LivecellRuntime) -> Option<usize> {
    if let Some(catalog) = runtime.catalog() {
        return Some(std::ptr::from_ref(catalog) as usize);
    }
    let cookie = runtime.locale_cookie_name();
    (!std::ptr::eq(cookie, LOCALE_COOKIE)).then_some(cookie.as_ptr() as usize)
}

pub(crate) fn set_negotiation(runtime: &LivecellRuntime, policy: LocaleNegotiation) {
    if let Some(key) = runtime_key(runtime)
        && let Ok(mut guard) = negotiation_store().write()
    {
        guard.insert(key, policy);
    }
}

fn negotiation_for(runtime: &LivecellRuntime) -> LocaleNegotiation {
    let Some(key) = runtime_key(runtime) else {
        return LocaleNegotiation::AcceptLanguage;
    };
    negotiation_store()
        .read()
        .ok()
        .and_then(|guard| guard.get(&key).copied())
        .unwrap_or(LocaleNegotiation::AcceptLanguage)
}

/// 没有注册 `I18nPlugin` 时由页面目录补一份 `LanguageSetup`，handler 参数 `RequestLanguage` 因此与页面同一协商、同一目录；
/// 注册了时沿用它的那一份，两边读的是同一组 `i18n.*` 与同一个语言 Cookie 名。
pub(crate) fn provide_language_setup(ctx: &PluginRun, runtime: &LivecellRuntime) -> PluginResult {
    if let Some(existing) = ctx.app_state().get::<LanguageSetup>() {
        runtime.set_locale_cookie_name(existing.cookie_name());
        set_negotiation(runtime, existing.negotiation());
        return Ok(());
    }
    let config = ctx.config::<I18nConfig>()?;
    let app = ctx.config::<AppConfig>()?;
    let cookie_name = resolve_cookie_name(&config, &app);
    runtime.set_locale_cookie_name(cookie_name.clone());
    set_negotiation(runtime, config.negotiation);
    let catalog = runtime.language(runtime.default_locale()).shared_catalog();
    let setup = LanguageSetup::new(
        runtime.default_locale(),
        runtime.supported_locales(),
        catalog,
    )
    .with_cookie_name(cookie_name)
    .with_negotiation(config.negotiation);
    ctx.provide(setup).map(drop)
}

pub(crate) fn negotiate(runtime: &LivecellRuntime, headers: &HeaderMap) -> Locale {
    let inputs = negotiation_for(runtime).filter_inputs(LocaleInputs {
        path: None,
        cookie: cookie(headers, runtime.locale_cookie_name()),
        viewer: None,
        accept_language: headers
            .get(ACCEPT_LANGUAGE)
            .and_then(|value| value.to_str().ok()),
    });
    runtime.negotiate_locale(inputs)
}

/// 公共可缓存首屏的 `Vary` 不含 `Cookie`，语言不读私有 Cookie；按 `i18n.negotiation` 决定是否采信 `Accept-Language`。
pub(crate) fn negotiate_public(runtime: &LivecellRuntime, headers: &HeaderMap) -> Locale {
    let inputs = negotiation_for(runtime).filter_inputs(LocaleInputs {
        path: None,
        cookie: None,
        viewer: None,
        accept_language: headers
            .get(ACCEPT_LANGUAGE)
            .and_then(|value| value.to_str().ok()),
    });
    runtime.negotiate_locale(inputs)
}

/// 接入节点协商出的标签：解析失败或不在本机集合里时回到默认值，mount 时再按集合复核。
pub(crate) fn from_wire(runtime: &LivecellRuntime, tag: Option<&str>) -> Locale {
    tag.and_then(|tag| Locale::parse(tag).ok())
        .unwrap_or_else(|| runtime.default_locale())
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
        return AppErr::unprocessable("invalid locale tag")
            .with_code("invalid_locale")
            .into_response();
    };
    if !state.runtime.supported_locales().contains(&locale) {
        return AppErr::unprocessable("unsupported locale")
            .with_code("livecell_locale_unsupported")
            .into_response();
    }
    let Ok(cookie) = HeaderValue::from_str(&locale_set_cookie_named(
        state.runtime.locale_cookie_name(),
        locale.as_str(),
        state.secure,
    )) else {
        return AppErr::unprocessable("invalid locale cookie value")
            .with_code("invalid_locale")
            .into_response();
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
    use kxed_core::http::Router;
    use kxed_core::http::body::Body;
    use kxed_core::http::{Request, StatusCode, header::CONTENT_TYPE};
    use kxed_livecell::{Catalog, LivecellRuntime, Locale};
    use std::sync::Arc;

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
            let response = app.clone().call_oneshot(request).await;
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = kxed_core::http::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(json["locale"], tag);
            assert_eq!(json["dir"], expected_dir);
        }
    }

    #[tokio::test]
    async fn locale_cookie_reads_only_configured_custom_cookie() {
        use super::negotiate;
        use kxed_core::http::HeaderMap;
        use kxed_core::http::header::{COOKIE, SET_COOKIE};

        let runtime = Arc::new(LivecellRuntime::default());
        runtime.set_locale_cookie_name("acme_locale");
        let catalog = Catalog::builder()
            .add_ftl("en", "hello = Hello")
            .and_then(|builder| builder.add_ftl("zh-CN", "hello = 你好"))
            .and_then(|builder| builder.add_ftl("ar", "hello = مرحبا"))
            .expect("catalog")
            .build();
        runtime
            .i18n(
                catalog,
                Locale::en(),
                vec![
                    Locale::en(),
                    Locale::parse("zh-CN").expect("zh-CN"),
                    Locale::parse("ar").expect("ar"),
                ],
            )
            .expect("install i18n");

        let mut both = HeaderMap::new();
        both.insert(COOKIE, "kxed_locale=ar; acme_locale=zh-CN".parse().unwrap());
        assert_eq!(negotiate(&runtime, &both).as_str(), "zh-CN");

        let mut other = HeaderMap::new();
        other.insert(COOKIE, "kxed_locale=ar".parse().unwrap());
        assert_eq!(negotiate(&runtime, &other).as_str(), "en");

        let app = switch_route(Router::new(), "/_livecell", runtime, false);
        let request = Request::post("/_livecell/locale")
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"locale":"zh-CN"}"#))
            .unwrap();
        let response = app.call_oneshot(request).await;
        assert_eq!(response.status(), StatusCode::OK);
        let set_cookie = response
            .headers()
            .get(SET_COOKIE)
            .and_then(|v| v.to_str().ok())
            .expect("Set-Cookie");
        assert!(
            set_cookie.starts_with("acme_locale=zh-CN;"),
            "unexpected Set-Cookie: {set_cookie}"
        );
    }

    #[test]
    fn negotiation_policy_controls_accept_language_on_first_screen() {
        use super::{negotiate, negotiate_public, set_negotiation};
        use crate::i18n::LocaleNegotiation;
        use kxed_core::http::HeaderMap;
        use kxed_core::http::header::{ACCEPT_LANGUAGE, COOKIE};

        let runtime = LivecellRuntime::default();
        let zh = Locale::parse("zh-CN").expect("zh-CN");
        let catalog = Catalog::builder()
            .add_ftl("zh-CN", "hello = 你好")
            .and_then(|builder| builder.add_ftl("en", "hello = Hello"))
            .expect("catalog")
            .build();
        runtime
            .i18n(catalog, zh.clone(), vec![zh, Locale::en()])
            .expect("install i18n");

        let mut en_browser = HeaderMap::new();
        en_browser.insert(ACCEPT_LANGUAGE, "en-US,en;q=0.9".parse().unwrap());
        let mut with_cookie = en_browser.clone();
        with_cookie.insert(COOKIE, "kxed_locale=en".parse().unwrap());

        set_negotiation(&runtime, LocaleNegotiation::AcceptLanguage);
        assert_eq!(negotiate(&runtime, &en_browser).as_str(), "en");
        assert_eq!(negotiate_public(&runtime, &en_browser).as_str(), "en");

        set_negotiation(&runtime, LocaleNegotiation::DefaultFirst);
        assert_eq!(negotiate(&runtime, &en_browser).as_str(), "zh-CN");
        assert_eq!(negotiate_public(&runtime, &en_browser).as_str(), "zh-CN");
        assert_eq!(negotiate(&runtime, &with_cookie).as_str(), "en");

        set_negotiation(&runtime, LocaleNegotiation::ExplicitOnly);
        assert_eq!(negotiate(&runtime, &en_browser).as_str(), "zh-CN");
        assert_eq!(negotiate_public(&runtime, &en_browser).as_str(), "zh-CN");
        assert_eq!(negotiate(&runtime, &with_cookie).as_str(), "en");
    }

    #[tokio::test]
    async fn switch_locale_rejects_invalid_and_unsupported_locales_with_app_err_json() {
        let runtime = Arc::new(LivecellRuntime::default());
        let catalog = Catalog::builder()
            .add_ftl("en", "hello = Hello")
            .expect("catalog")
            .build();
        runtime
            .i18n(catalog, Locale::en(), vec![Locale::en()])
            .expect("install i18n");
        let app = switch_route(Router::new(), "/_livecell", runtime, false);

        for (tag, expected_code) in [
            ("", "invalid_locale"),
            ("fr", "livecell_locale_unsupported"),
        ] {
            let request = Request::post("/_livecell/locale")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(format!(r#"{{"locale":"{tag}"}}"#)))
                .unwrap();
            let response = app.clone().call_oneshot(request).await;
            assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
            let bytes = kxed_core::http::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(json["error"], expected_code, "body={json}");
            assert!(json["message"].as_str().is_some_and(|m| !m.is_empty()));
        }
    }
}
