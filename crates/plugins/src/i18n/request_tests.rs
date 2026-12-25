use crate::i18n::{I18nPlugin, LanguageSetup, LocaleNegotiation, PreferredLocale, RequestLanguage};
use kxed_core::http::extract::FromRequestParts;
use kxed_core::http::header::{ACCEPT_LANGUAGE, COOKIE};
use kxed_core::http::{HeaderMap, Request};
use kxed_core::plugin::AppState;
use kxed_core::testing::PluginHarness;
use kxed_core::{RequestContext, RequestScheme};
use kxed_i18n::{Locale, TextDirection};
use kxed_web_site::SitePolicy;
use std::sync::Arc;

fn setup(cookie_name: Option<&str>) -> Arc<LanguageSetup> {
    let mut setup = LanguageSetup::new(
        Locale::en(),
        vec![
            Locale::en(),
            Locale::parse("zh-CN").unwrap(),
            Locale::parse("ar").unwrap(),
        ],
        None,
    );
    if let Some(name) = cookie_name {
        setup = setup.with_cookie_name(name);
    }
    Arc::new(setup)
}

async fn extract_language(request: Request<()>) -> RequestLanguage {
    let (mut parts, _) = request.into_parts();
    RequestLanguage::from_request_parts(&mut parts, &())
        .await
        .expect("extract RequestLanguage")
}

#[test]
fn site_policy_single_locale_forces_path_precedence_over_cookie_viewer_and_header() {
    let mut headers = HeaderMap::new();
    headers.insert(COOKIE, "kxed_locale=zh-CN".parse().unwrap());
    headers.insert(ACCEPT_LANGUAGE, "en;q=1.0".parse().unwrap());
    let policy = SitePolicy::new().with_locale("ar", ["ar"]);
    let language = RequestLanguage::negotiate_with_policy(setup(None), &headers, Some(&policy))
        .prefer(Some("zh-CN"));
    assert_eq!(language.locale().as_str(), "ar");
    assert_eq!(language.direction(), TextDirection::Rtl);
}

#[test]
fn site_policy_multi_locale_bounds_supported_set_and_default() {
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT_LANGUAGE, "ar;q=1.0".parse().unwrap());
    let policy = SitePolicy::new().with_locale("zh-CN", ["zh-CN", "en"]);
    let language = RequestLanguage::negotiate_with_policy(setup(None), &headers, Some(&policy));
    assert_eq!(language.locale().as_str(), "zh-CN");
    assert_eq!(language.direction(), TextDirection::Ltr);
}

#[test]
fn custom_cookie_name_reads_only_configured_cookie_without_cross_app_leakage() {
    let mut both = HeaderMap::new();
    both.insert(COOKIE, "kxed_locale=en; acme_locale=zh-CN".parse().unwrap());
    let lang = RequestLanguage::negotiate_with_policy(setup(Some("acme_locale")), &both, None);
    assert_eq!(lang.locale().as_str(), "zh-CN");
    let header = lang.switch_cookie("zh-CN", true).unwrap();
    assert!(
        header
            .header_value()
            .to_str()
            .unwrap()
            .starts_with("acme_locale=zh-CN;")
    );

    let mut other_app_cookie = HeaderMap::new();
    other_app_cookie.insert(COOKIE, "kxed_locale=zh-CN".parse().unwrap());
    let isolated =
        RequestLanguage::negotiate_with_policy(setup(Some("acme_locale")), &other_app_cookie, None);
    assert_eq!(isolated.locale().as_str(), "en");
}

#[tokio::test]
async fn switch_cookie_auto_matches_request_protocol_scheme() {
    let state = AppState::with_framework_state(LanguageSetup::new(
        Locale::en(),
        vec![Locale::en(), Locale::parse("zh-CN").unwrap()],
        None,
    ))
    .expect("state");

    // 1. 普通 HTTP 请求：不带 Secure 属性。
    let mut http_req = Request::builder()
        .uri("http://local.test/")
        .body(())
        .unwrap();
    http_req
        .extensions_mut()
        .insert(RequestContext::new("req-http", state.clone()));
    let http_lang = extract_language(http_req).await;
    let http_cookie = http_lang.switch_cookie_auto("zh-CN").unwrap();
    let http_val = http_cookie.header_value().to_str().unwrap();
    assert!(!http_val.contains("; Secure"), "{http_val}");

    // 2. RequestScheme::Https：自动带 Secure 属性。
    let mut https_req = Request::builder().uri("/").body(()).unwrap();
    https_req
        .extensions_mut()
        .insert(RequestContext::new("req-https", state.clone()));
    https_req.extensions_mut().insert(RequestScheme::Https);
    let https_lang = extract_language(https_req).await;
    let https_cookie = https_lang.switch_cookie_auto("zh-CN").unwrap();
    let https_val = https_cookie.header_value().to_str().unwrap();
    assert!(https_val.contains("; Secure"), "{https_val}");

    // 3. 未挂载 SecurityPlugin 时通过 X-Forwarded-Proto: https 自动带 Secure。
    let mut xfp_req = Request::builder()
        .uri("/")
        .header("x-forwarded-proto", "https")
        .body(())
        .unwrap();
    xfp_req
        .extensions_mut()
        .insert(RequestContext::new("req-xfp", state.clone()));
    let xfp_lang = extract_language(xfp_req).await;
    let xfp_val = xfp_lang
        .switch_cookie_auto("zh-CN")
        .unwrap()
        .header_value()
        .to_str()
        .unwrap()
        .to_owned();
    assert!(xfp_val.contains("; Secure"), "{xfp_val}");

    // 4. SecurityPlugin 显式判定 RequestScheme::Http 时忽略伪造的 X-Forwarded-Proto。
    let mut spoof_req = Request::builder()
        .uri("/")
        .header("x-forwarded-proto", "https")
        .body(())
        .unwrap();
    spoof_req
        .extensions_mut()
        .insert(RequestContext::new("req-spoof", state));
    spoof_req.extensions_mut().insert(RequestScheme::Http);
    let spoof_lang = extract_language(spoof_req).await;
    let spoof_val = spoof_lang
        .switch_cookie_auto("zh-CN")
        .unwrap()
        .header_value()
        .to_str()
        .unwrap()
        .to_owned();
    assert!(!spoof_val.contains("; Secure"), "{spoof_val}");
}

#[tokio::test]
async fn i18n_plugin_derives_slug_cookie_name_and_respects_explicit_override() {
    let dir = tempfile::tempdir().expect("tempdir");
    let en = dir.path().join("en");
    std::fs::create_dir_all(&en).unwrap();
    std::fs::write(en.join("common.ftl"), "hello = Hello\n").unwrap();

    let mut derived = PluginHarness::new()
        .config_override("app.slug", "myshop")
        .config_override("i18n.dir", dir.path().display().to_string())
        .plugin(I18nPlugin::new())
        .boot()
        .await
        .expect("boot with app.slug");
    assert_eq!(
        derived
            .require_state::<LanguageSetup>()
            .unwrap()
            .cookie_name(),
        "myshop_locale"
    );
    derived.shutdown().await.unwrap();

    let mut overridden = PluginHarness::new()
        .config_override("app.slug", "myshop")
        .config_override("i18n.dir", dir.path().display().to_string())
        .config_override("i18n.cookie_name", "custom_lang")
        .plugin(I18nPlugin::new())
        .boot()
        .await
        .expect("boot with explicit cookie_name");
    assert_eq!(
        overridden
            .require_state::<LanguageSetup>()
            .unwrap()
            .cookie_name(),
        "custom_lang"
    );
    overridden.shutdown().await.unwrap();
}

#[tokio::test]
async fn default_first_ignores_accept_language_but_honors_cookie_query_and_viewer() {
    let zh = Locale::parse("zh-CN").unwrap();
    let en = Locale::parse("en-US").unwrap();
    let setup = LanguageSetup::new(zh.clone(), vec![zh, en], None)
        .with_cookie_name("ops_locale")
        .with_negotiation(LocaleNegotiation::DefaultFirst);
    let state = AppState::with_framework_state(setup).expect("state");

    // 1. 英文浏览器 Accept-Language 不覆盖中文默认语言。
    let mut browser = Request::builder()
        .uri("/admin")
        .header(ACCEPT_LANGUAGE, "en-US,en;q=0.9")
        .body(())
        .unwrap();
    browser
        .extensions_mut()
        .insert(RequestContext::new("req-df-1", state.clone()));
    let lang = extract_language(browser).await;
    assert_eq!(lang.locale().as_str(), "zh-CN");
    // viewer 偏好在 DefaultFirst 下仍然生效。
    assert_eq!(lang.prefer(Some("en-US")).locale().as_str(), "en-US");

    // 2. 显式 Cookie 生效。
    let mut with_cookie = Request::builder()
        .uri("/admin")
        .header(ACCEPT_LANGUAGE, "en-US")
        .header(COOKIE, "ops_locale=en-US")
        .body(())
        .unwrap();
    with_cookie
        .extensions_mut()
        .insert(RequestContext::new("req-df-2", state.clone()));
    assert_eq!(
        extract_language(with_cookie).await.locale().as_str(),
        "en-US"
    );

    // 3. URL Query ?locale= 显式覆写生效。
    let mut with_query = Request::builder()
        .uri("/admin?tab=orders&locale=en-US")
        .header(ACCEPT_LANGUAGE, "zh-CN")
        .body(())
        .unwrap();
    with_query
        .extensions_mut()
        .insert(RequestContext::new("req-df-3", state));
    assert_eq!(
        extract_language(with_query).await.locale().as_str(),
        "en-US"
    );
}

#[tokio::test]
async fn explicit_only_ignores_accept_language_and_viewer_preference() {
    let zh = Locale::parse("zh-CN").unwrap();
    let en = Locale::parse("en-US").unwrap();
    let setup = LanguageSetup::new(zh.clone(), vec![zh, en], None)
        .with_negotiation(LocaleNegotiation::ExplicitOnly);
    let state = AppState::with_framework_state(setup).expect("state");

    let mut req = Request::builder()
        .uri("/admin")
        .header(ACCEPT_LANGUAGE, "en-US")
        .body(())
        .unwrap();
    req.extensions_mut()
        .insert(RequestContext::new("req-eo-1", state.clone()));
    let lang = extract_language(req).await.prefer(Some("en-US"));
    assert_eq!(lang.locale().as_str(), "zh-CN");

    let mut with_cookie = Request::builder()
        .uri("/admin")
        .header(COOKIE, "kxed_locale=en-US")
        .body(())
        .unwrap();
    with_cookie
        .extensions_mut()
        .insert(RequestContext::new("req-eo-2", state));
    assert_eq!(
        extract_language(with_cookie).await.locale().as_str(),
        "en-US"
    );
}

#[tokio::test]
async fn i18n_plugin_loads_negotiation_policy_from_config() {
    let dir = tempfile::tempdir().expect("tempdir");
    for tag in ["zh-CN", "en"] {
        let sub = dir.path().join(tag);
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("common.ftl"), "hello = hi\n").unwrap();
    }

    let mut app = PluginHarness::new()
        .config_override("i18n.dir", dir.path().display().to_string())
        .config_override("i18n.default_locale", "zh-CN")
        .config_override("i18n.supported", "zh-CN,en")
        .config_override("i18n.negotiation", "default_first")
        .plugin(I18nPlugin::new())
        .boot()
        .await
        .expect("boot with default_first");
    assert_eq!(
        app.require_state::<LanguageSetup>().unwrap().negotiation(),
        LocaleNegotiation::DefaultFirst
    );
    app.shutdown().await.unwrap();
}

#[test]
fn locale_selection_ignores_other_apps_across_cookie_headers() {
    for name in ["acme_locale", "portal_locale"] {
        for default in ["ar", "en", "zh-CN"] {
            for own in [None, Some("en"), Some("zh-CN"), Some("ar")] {
                for split in [false, true] {
                    for reverse in [false, true] {
                        let mut pairs =
                            vec![format!("kxed_locale={default}"), format!("other_{name}=ar")];
                        if let Some(value) = own {
                            pairs.push(format!("{name}={value}"));
                        }
                        if reverse {
                            pairs.reverse();
                        }
                        if !split {
                            pairs = vec![pairs.join("; ")];
                        }
                        let mut headers = HeaderMap::new();
                        for pair in pairs {
                            headers.append(COOKIE, pair.parse().unwrap());
                        }
                        assert_eq!(super::configured_cookie(&headers, name), own);
                        let language = RequestLanguage::negotiate_with_policy(
                            setup(Some(name)),
                            &headers,
                            None,
                        );
                        assert_eq!(
                            language.locale().as_str(),
                            own.unwrap_or("en"),
                            "{name} {headers:?}"
                        );
                    }
                }
            }
        }
    }
}

#[tokio::test]
async fn user_preference_before_cookie_prioritizes_request_context_preferred_locale_and_rtl() {
    let en = Locale::en();
    let zh = Locale::parse("zh-CN").unwrap();
    let ar = Locale::parse("ar").unwrap();
    let setup = LanguageSetup::new(en.clone(), vec![en, zh, ar], None)
        .with_negotiation(LocaleNegotiation::UserPreferenceBeforeCookie);
    let state = AppState::with_framework_state(setup).expect("state");

    // 1. 请求上下文注入 PreferredLocale 时自动生效，且优先于游客 Cookie 与 Accept-Language。
    let mut with_pref = Request::builder()
        .uri("/dashboard")
        .header(COOKIE, "kxed_locale=zh-CN")
        .header(ACCEPT_LANGUAGE, "en")
        .body(())
        .unwrap();
    let req_ctx = RequestContext::new("req-upbc-1", state.clone());
    PreferredLocale::attach(&req_ctx, "ar");
    with_pref.extensions_mut().insert(req_ctx);
    let lang = extract_language(with_pref).await;
    assert_eq!(lang.locale().as_str(), "ar");
    assert_eq!(lang.direction(), TextDirection::Rtl);
    assert!(lang.is_rtl());
    assert_eq!(lang.dir_attr(), "rtl");
    assert_eq!(lang.viewer_locale(), Some("ar"));

    // 2. 路径/Query 显式参数仍然高于用户 preferred_locale。
    let mut with_query = Request::builder()
        .uri("/dashboard?locale=zh-CN")
        .header(COOKIE, "kxed_locale=en")
        .body(())
        .unwrap();
    let req_ctx = RequestContext::new("req-upbc-2", state.clone());
    PreferredLocale::attach(&req_ctx, "ar");
    with_query.extensions_mut().insert(req_ctx);
    let lang = extract_language(with_query).await;
    assert_eq!(lang.locale().as_str(), "zh-CN");
    assert!(!lang.is_rtl());

    // 3. 无用户偏好时回退到游客 Cookie，再回退到 Accept-Language 与默认语言。
    let mut guest_cookie = Request::builder()
        .uri("/dashboard")
        .header(COOKIE, "kxed_locale=zh-CN")
        .header(ACCEPT_LANGUAGE, "ar")
        .body(())
        .unwrap();
    guest_cookie
        .extensions_mut()
        .insert(RequestContext::new("req-upbc-3", state.clone()));
    assert_eq!(
        extract_language(guest_cookie).await.locale().as_str(),
        "zh-CN"
    );

    let mut guest_header = Request::builder()
        .uri("/dashboard")
        .header(ACCEPT_LANGUAGE, "ar")
        .body(())
        .unwrap();
    guest_header
        .extensions_mut()
        .insert(RequestContext::new("req-upbc-4", state.clone()));
    assert_eq!(extract_language(guest_header).await.locale().as_str(), "ar");

    // 4. Identity metadata 里的 preferred_locale 也能被自动感知，无需 handler 手工调 .prefer(...)。
    let mut from_identity = Request::builder()
        .uri("/dashboard")
        .header(COOKIE, "kxed_locale=en")
        .body(())
        .unwrap();
    let req_ctx = RequestContext::new("req-upbc-5", state);
    let guard = kxed_core::request::GuardName::new("web").unwrap();
    let identity = kxed_core::request::Identity::new(guard, "u-1", "session")
        .unwrap()
        .with_metadata([("preferred_locale", "zh-CN")])
        .unwrap();
    req_ctx.set_identity(Arc::new(identity)).unwrap();
    from_identity.extensions_mut().insert(req_ctx);
    assert_eq!(
        extract_language(from_identity).await.locale().as_str(),
        "zh-CN"
    );
}

#[tokio::test]
async fn i18n_plugin_loads_user_preference_before_cookie_from_config() {
    let dir = tempfile::tempdir().expect("tempdir");
    for tag in ["en", "zh-CN", "ar"] {
        let sub = dir.path().join(tag);
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("common.ftl"), "hello = hi\n").unwrap();
    }
    let mut app = PluginHarness::new()
        .config_override("i18n.dir", dir.path().display().to_string())
        .config_override("i18n.default_locale", "en")
        .config_override("i18n.supported", "en,zh-CN,ar")
        .config_override("i18n.negotiation", "user_preference_before_cookie")
        .plugin(I18nPlugin::new())
        .boot()
        .await
        .expect("boot with user_preference_before_cookie");
    assert_eq!(
        app.require_state::<LanguageSetup>().unwrap().negotiation(),
        LocaleNegotiation::UserPreferenceBeforeCookie
    );
    app.shutdown().await.unwrap();
}
