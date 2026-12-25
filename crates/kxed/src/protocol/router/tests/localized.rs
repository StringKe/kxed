//! `Router::localized_routes`、`Router::localized_root_redirect` 与 `RequestLanguage` 联动测试。

use super::super::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{ACCEPT_LANGUAGE, LOCATION, VARY};
use axum::http::{Method, StatusCode};
use kxed_web_site::SitePolicy;

async fn call(
    service: &mut axum::Router,
    request: Request,
) -> (StatusCode, axum::http::HeaderMap, String) {
    let response = tower_service::Service::call(service, request)
        .await
        .expect("infallible");
    let status = response.status();
    let headers = response.headers().clone();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    (status, headers, String::from_utf8_lossy(&body).into_owned())
}

#[tokio::test]
async fn localized_routes_mounts_prefixed_subtrees_and_injects_site_locale_policy() {
    let mut router = Router::new();
    router.localized_routes(&["en", "zh-cn", "ar"], "en", |localized| {
        localized.get("/about", |policy: SitePolicy| async move {
            format!(
                "default={};supported={}",
                policy.locale.default_locale.as_deref().unwrap_or(""),
                policy.locale.supported_locales.join(",")
            )
        });
    });

    let mut service = router.into_axum().expect("router");
    for (path, expected) in [
        ("/en/about", "default=en;supported=en"),
        ("/zh-CN/about", "default=zh-CN;supported=zh-CN"),
        ("/ar/about", "default=ar;supported=ar"),
    ] {
        let request = Request::builder()
            .method(Method::GET)
            .uri(path)
            .body(Body::empty())
            .unwrap();
        let (status, _, body) = call(&mut service, request).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(body, expected, "{path}");
    }

    let missing = Request::builder()
        .method(Method::GET)
        .uri("/fr/about")
        .body(Body::empty())
        .unwrap();
    let (status, _, _) = call(&mut service, missing).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[test]
fn localized_routes_and_redirect_reject_invalid_locale_arguments() {
    let mut empty = Router::new();
    empty.localized_routes(&[], "en", |_| {});
    assert_eq!(empty.startup_errors.len(), 1);

    let mut bad_tag = Router::new();
    bad_tag.localized_routes(&["en", "not a tag!"], "en", |_| {});
    assert_eq!(bad_tag.startup_errors.len(), 1);

    let mut duplicate = Router::new();
    duplicate.localized_routes(&["zh-CN", "zh-cn"], "zh-CN", |_| {});
    assert!(duplicate.startup_errors[0].contains("duplicate locale"));

    let mut missing_default = Router::new();
    missing_default.localized_root_redirect(&["en", "ar"], "zh-CN");
    assert!(missing_default.startup_errors[0].contains("must be listed in locales"));
}

#[tokio::test]
async fn localized_root_redirect_negotiates_accept_language_with_vary_header() {
    let mut router = Router::new();
    router
        .localized_root_redirect(&["en", "ar", "zh-CN"], "en")
        .group("/docs", |docs| {
            docs.localized_root_redirect(&["en", "ar"], "en");
        });

    let mut service = router.into_axum().expect("router");
    for (uri, accept, expected_location) in [
        ("/", Some("ar-SA,ar;q=0.9"), "/ar"),
        (
            "/?ref=home",
            Some("zh-CN,zh;q=0.8,en;q=0.5"),
            "/zh-CN?ref=home",
        ),
        ("/", Some("fr-FR,de;q=0.5"), "/en"),
        ("/", None, "/en"),
        ("/docs", Some("ar-EG;q=0.9,en;q=0.2"), "/docs/ar"),
    ] {
        let mut builder = Request::builder().method(Method::GET).uri(uri);
        if let Some(header) = accept {
            builder = builder.header(ACCEPT_LANGUAGE, header);
        }
        let (status, headers, _) = call(&mut service, builder.body(Body::empty()).unwrap()).await;
        assert_eq!(status, StatusCode::FOUND, "{uri} {accept:?}");
        assert_eq!(headers[LOCATION], expected_location, "{uri} {accept:?}");
        assert_eq!(headers[VARY], "Accept-Language", "{uri} {accept:?}");
    }
}

#[cfg(feature = "i18n")]
#[tokio::test]
async fn localized_routes_enforce_path_locale_in_request_language_end_to_end() {
    use crate::plugins::i18n::{Catalog, I18n, LanguageSetup, Locale, MessageArg, RequestLanguage};
    use axum::http::header::COOKIE;
    use kxed_core::RequestContext;
    use kxed_core::plugin::AppState;

    let catalog = Catalog::builder()
        .add_ftl("en", "welcome = Welcome { $brand }")
        .and_then(|builder| builder.add_ftl("zh-CN", "welcome = 欢迎 { $brand }"))
        .and_then(|builder| builder.add_ftl("ar", "welcome = مرحباً { $brand }"))
        .expect("catalog")
        .build();
    let i18n = I18n::new(
        catalog,
        Locale::en(),
        vec![
            Locale::en(),
            Locale::parse("zh-CN").unwrap(),
            Locale::parse("ar").unwrap(),
        ],
    )
    .expect("i18n");
    let state = AppState::with_framework_state(LanguageSetup::from(&i18n)).expect("state");

    let mut router = Router::new();
    router
        .localized_root_redirect(&["en", "zh-CN", "ar"], "en")
        .localized_routes(&["en", "zh-CN", "ar"], "en", |localized| {
            localized.get("/welcome", |language: RequestLanguage| async move {
                let language = language.prefer(Some("zh-CN"));
                let text = language.t_with("welcome", &[("brand", MessageArg::from("kxed"))]);
                format!("{}|{}|{text}", language.locale(), language.direction())
            });
        });

    let mut service = router.into_axum().expect("router");
    let mut request = Request::builder()
        .method(Method::GET)
        .uri("/ar/welcome")
        .header(COOKIE, "kxed_locale=en")
        .header(ACCEPT_LANGUAGE, "zh-CN,zh;q=0.9")
        .body(Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(RequestContext::new("req-ar", state.clone()));
    let (status, _, body) = call(&mut service, request).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "ar|rtl|مرحباً \u{2068}kxed\u{2069}");

    let mut en_request = Request::builder()
        .method(Method::GET)
        .uri("/en/welcome")
        .header(COOKIE, "kxed_locale=ar")
        .body(Body::empty())
        .unwrap();
    en_request
        .extensions_mut()
        .insert(RequestContext::new("req-en", state));
    let (status, _, body) = call(&mut service, en_request).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "en|ltr|Welcome kxed");
}

#[tokio::test]
async fn localized_root_redirect_respects_prefixed_and_default_locale_cookie() {
    use axum::http::header::COOKIE;
    use kxed_core::plugin::AppState;
    use kxed_core::{ConfigLoader, RequestContext};

    let mut router = Router::new();
    router.localized_root_redirect(&["en", "zh-CN", "ar"], "en");
    let mut service = router.into_axum().expect("router");

    let mut default_req = Request::builder()
        .method(Method::GET)
        .uri("/")
        .header(COOKIE, "kxed_locale=ar")
        .header(ACCEPT_LANGUAGE, "zh-CN")
        .body(Body::empty())
        .unwrap();
    default_req
        .extensions_mut()
        .insert(RequestContext::new("default", AppState::default()));
    let (status, headers, _) = call(&mut service, default_req).await;
    assert_eq!(status, StatusCode::FOUND);
    assert_eq!(headers[LOCATION], "/ar");

    let repo = ConfigLoader::testing()
        .with_override("app.slug", "acme")
        .unwrap()
        .load()
        .unwrap();
    let state = AppState::default();
    state.insert("test", repo).unwrap();
    let mut prefixed_req = Request::builder()
        .method(Method::GET)
        .uri("/")
        .header(COOKIE, "kxed_locale=ar; acme_locale=zh-CN")
        .header(ACCEPT_LANGUAGE, "en")
        .body(Body::empty())
        .unwrap();
    prefixed_req
        .extensions_mut()
        .insert(RequestContext::new("prefixed", state));
    let (status, headers, _) = call(&mut service, prefixed_req).await;
    assert_eq!(status, StatusCode::FOUND);
    assert_eq!(headers[LOCATION], "/zh-CN");
}

#[cfg(feature = "i18n")]
#[tokio::test]
async fn localized_root_redirect_honors_i18n_config_cookie_name_and_negotiation() {
    use crate::plugins::i18n::{LanguageSetup, Locale, LocaleNegotiation, RouteLocaleRule};
    use axum::http::header::COOKIE;
    use kxed_core::plugin::AppState;
    use kxed_core::{ConfigLoader, RequestContext};
    use kxed_web_site::SiteLocalePolicy;

    let mut router = Router::new();
    router
        .localized_root_redirect(&["en", "zh-CN", "ar"], "en")
        .group("/docs", |docs| {
            docs.localized_root_redirect(&["en", "zh-CN", "ar"], "en");
        });
    let mut service = router.into_axum().expect("router");

    // 1. 直接读取 I18nConfig.cookie_name 与 I18nConfig.negotiation = default_first。
    let repo = ConfigLoader::testing()
        .with_override("i18n.cookie_name", "custom_lang")
        .unwrap()
        .with_override("i18n.negotiation", "default_first")
        .unwrap()
        .load()
        .unwrap();
    let cfg_state = AppState::default();
    cfg_state.insert("test", repo).unwrap();

    // 无 custom_lang cookie 时即使带 Accept-Language: ar 也因 default_first 落回默认语言 en。
    let mut ignored_accept = Request::builder()
        .method(Method::GET)
        .uri("/")
        .header(COOKIE, "kxed_locale=ar")
        .header(ACCEPT_LANGUAGE, "ar-SA,ar;q=0.9")
        .body(Body::empty())
        .unwrap();
    ignored_accept
        .extensions_mut()
        .insert(RequestContext::new("cfg-default", cfg_state.clone()));
    let (status, headers, _) = call(&mut service, ignored_accept).await;
    assert_eq!(status, StatusCode::FOUND);
    assert_eq!(headers[LOCATION], "/en");

    // 携带配置的 custom_lang cookie 时精确采信。
    let mut with_custom_cookie = Request::builder()
        .method(Method::GET)
        .uri("/")
        .header(COOKIE, "kxed_locale=ar; custom_lang=zh-CN")
        .header(ACCEPT_LANGUAGE, "ar")
        .body(Body::empty())
        .unwrap();
    with_custom_cookie
        .extensions_mut()
        .insert(RequestContext::new("cfg-cookie", cfg_state));
    let (status, headers, _) = call(&mut service, with_custom_cookie).await;
    assert_eq!(status, StatusCode::FOUND);
    assert_eq!(headers[LOCATION], "/zh-CN");

    // 2. 注入 LanguageSetup 与路由级 RouteLocaleRule（独立 cookie_name 与 ExplicitOnly）。
    let setup = LanguageSetup::new(
        Locale::en(),
        vec![
            Locale::en(),
            Locale::parse("zh-CN").unwrap(),
            Locale::parse("ar").unwrap(),
        ],
        None,
    )
    .with_cookie_name("site_lang")
    .with_negotiation(LocaleNegotiation::AcceptLanguage)
    .with_route_locale_rules(vec![
        RouteLocaleRule::new("/docs", SiteLocalePolicy::default())
            .with_cookie_name("docs_lang")
            .with_negotiation(LocaleNegotiation::ExplicitOnly),
    ]);
    let setup_state = AppState::with_framework_state(setup).expect("setup state");

    let mut docs_no_cookie = Request::builder()
        .method(Method::GET)
        .uri("/docs")
        .header(COOKIE, "site_lang=ar")
        .header(ACCEPT_LANGUAGE, "zh-CN")
        .body(Body::empty())
        .unwrap();
    docs_no_cookie
        .extensions_mut()
        .insert(RequestContext::new("docs-default", setup_state.clone()));
    let (status, headers, _) = call(&mut service, docs_no_cookie).await;
    assert_eq!(status, StatusCode::FOUND);
    assert_eq!(headers[LOCATION], "/docs/en");

    let mut docs_cookie = Request::builder()
        .method(Method::GET)
        .uri("/docs")
        .header(COOKIE, "site_lang=ar; docs_lang=zh-CN")
        .body(Body::empty())
        .unwrap();
    docs_cookie
        .extensions_mut()
        .insert(RequestContext::new("docs-cookie", setup_state));
    let (status, headers, _) = call(&mut service, docs_cookie).await;
    assert_eq!(status, StatusCode::FOUND);
    assert_eq!(headers[LOCATION], "/docs/zh-CN");
}
