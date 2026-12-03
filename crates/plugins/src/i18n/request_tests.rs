use crate::i18n::{I18nPlugin, LanguageSetup, RequestLanguage};
use axum::extract::FromRequestParts;
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE};
use axum::http::{HeaderMap, Request};
use kxed_core::plugin::AppState;
use kxed_core::testing::PluginHarness;
use kxed_core::{RequestContext, RequestScheme, SitePolicy};
use kxed_i18n::{Locale, TextDirection};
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
fn custom_cookie_name_reads_prefixed_cookie_and_falls_back_to_legacy_kxed_locale() {
    let mut both = HeaderMap::new();
    both.insert(COOKIE, "kxed_locale=en; acme_locale=zh-CN".parse().unwrap());
    let lang = RequestLanguage::negotiate_with_policy(setup(Some("acme_locale")), &both, None);
    assert_eq!(lang.locale().as_str(), "zh-CN");
    let header = lang.switch_cookie("zh-CN", true).unwrap();
    assert!(header
        .header_value()
        .to_str()
        .unwrap()
        .starts_with("acme_locale=zh-CN;"));

    let mut legacy_only = HeaderMap::new();
    legacy_only.insert(COOKIE, "kxed_locale=zh-CN".parse().unwrap());
    let fallback =
        RequestLanguage::negotiate_with_policy(setup(Some("acme_locale")), &legacy_only, None);
    assert_eq!(fallback.locale().as_str(), "zh-CN");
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
