use crate::i18n::{
    build_locale_prefix_redirect, extract_path_locale, I18nPlugin, LocaleNegotiation,
    RequestLanguage, RouteLocaleRule,
};
use axum::extract::FromRequestParts;
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE, LOCATION, VARY};
use axum::http::{Request, StatusCode};
use kxed_core::testing::PluginHarness;
use kxed_core::RequestContext;
use kxed_i18n::{Locale, TextDirection};
use kxed_web_site::SitePolicy;
use std::sync::Arc;

async fn extract_language(request: Request<()>) -> RequestLanguage {
    let (mut parts, _) = request.into_parts();
    RequestLanguage::from_request_parts(&mut parts, &())
        .await
        .expect("extract RequestLanguage")
}

#[tokio::test]
async fn route_locale_rules_separate_admin_single_locale_and_public_multi_locale() {
    let admin_policy = SitePolicy::new().with_locale("zh-CN", ["zh-CN"]).locale;
    let public_policy = SitePolicy::new()
        .with_locale("en-US", ["en-US", "hi", "ur"])
        .locale;

    let mut app = PluginHarness::new()
        .plugin(
            I18nPlugin::with_locales("zh-CN", ["zh-CN"])
                .with_bundle("zh-CN", "hello = 你好\n")
                .with_bundle("en-US", "hello = Hello\n")
                .with_bundle("hi", "hello = नमस्ते\n")
                .with_bundle("ur", "hello = السلام علیکم\n")
                .with_route_locale_policy("/admin", admin_policy)
                .with_route_locale_rule(
                    RouteLocaleRule::new("/", public_policy)
                        .with_path_prefix_extraction(true)
                        .with_negotiation(LocaleNegotiation::AcceptLanguage)
                        .with_cookie_name("store_locale"),
                ),
        )
        .boot()
        .await
        .expect("boot I18nPlugin with route locale rules");

    let state = app.app_state();

    // 1. 后台 /admin 强锁 zh-CN，不受 Accept-Language 与任何 cookie 干扰。
    let mut admin_req = Request::builder()
        .uri("/admin/users")
        .header(ACCEPT_LANGUAGE, "hi,en-US;q=0.9")
        .header(COOKIE, "store_locale=ur; kxed_locale=en-US")
        .body(())
        .unwrap();
    admin_req
        .extensions_mut()
        .insert(RequestContext::new("req-admin", state.clone()));
    let admin_lang = extract_language(admin_req).await;
    assert_eq!(admin_lang.locale().as_str(), "zh-CN");
    assert_eq!(admin_lang.t("hello"), "你好");
    assert!(admin_lang.switch_cookie("hi", true).is_none());

    // 2. C 端路径前缀 /{locale}/... 自动提取并命中独立多语言支持集（即使全局 i18n.supported 仅 zh-CN）。
    let mut hi_req = Request::builder()
        .uri("/hi/deities/ganesha")
        .header(ACCEPT_LANGUAGE, "en-US")
        .body(())
        .unwrap();
    hi_req
        .extensions_mut()
        .insert(RequestContext::new("req-hi", state.clone()));
    let hi_lang = extract_language(hi_req).await;
    assert_eq!(hi_lang.locale().as_str(), "hi");
    assert_eq!(hi_lang.direction(), TextDirection::Ltr);
    assert_eq!(hi_lang.t("hello"), "नमस्ते");

    // 3. RTL 语言路径前缀（ur）正确识别且 switch_cookie 写入路由级独立 cookie 名。
    let mut ur_req = Request::builder()
        .uri("/ur/deities")
        .body(())
        .unwrap();
    ur_req
        .extensions_mut()
        .insert(RequestContext::new("req-ur", state.clone()));
    let ur_lang = extract_language(ur_req).await;
    assert_eq!(ur_lang.locale().as_str(), "ur");
    assert_eq!(ur_lang.direction(), TextDirection::Rtl);
    let cookie = ur_lang.switch_cookie("hi", true).expect("switch to hi");
    assert!(cookie
        .header_value()
        .to_str()
        .unwrap()
        .starts_with("store_locale=hi;"));

    // 4. C 端无前缀路径走独立 cookie 与 Accept-Language 协商，且不读后台 cookie。
    let mut c_cookie_req = Request::builder()
        .uri("/deities")
        .header(COOKIE, "kxed_locale=zh-CN; store_locale=hi")
        .header(ACCEPT_LANGUAGE, "en-US")
        .body(())
        .unwrap();
    c_cookie_req
        .extensions_mut()
        .insert(RequestContext::new("req-c-cookie", state.clone()));
    assert_eq!(extract_language(c_cookie_req).await.locale().as_str(), "hi");

    // 5. 请求级 SitePolicy::locale 可以叠加覆写路由级规则。
    let mut override_req = Request::builder()
        .uri("/hi/deities")
        .body(())
        .unwrap();
    override_req
        .extensions_mut()
        .insert(RequestContext::new("req-override", state));
    SitePolicy::attach_to_extensions(
        override_req.extensions_mut(),
        Arc::new(SitePolicy::new().with_locale("en-US", ["en-US"])),
    );
    assert_eq!(
        extract_language(override_req).await.locale().as_str(),
        "en-US"
    );

    app.shutdown().await.unwrap();
}

#[test]
fn extract_path_locale_and_prefix_redirect_handle_root_nested_and_query() {
    let supported = vec![
        Locale::parse("en-US").unwrap(),
        Locale::parse("hi").unwrap(),
        Locale::parse("ur").unwrap(),
    ];

    let (loc, rest) = extract_path_locale("/hi/deities/shiva", &supported).expect("hi nested");
    assert_eq!(loc.as_str(), "hi");
    assert_eq!(rest, "/deities/shiva");

    let (loc, rest) = extract_path_locale("/en-us", &supported).expect("case-insensitive root");
    assert_eq!(loc.as_str(), "en-US");
    assert_eq!(rest, "/");

    assert!(extract_path_locale("/zh-CN/admin", &supported).is_none());
    assert!(extract_path_locale("/", &supported).is_none());

    let hi = Locale::parse("hi").unwrap();
    let root_redirect = build_locale_prefix_redirect("/", Some("ref=qr"), &hi);
    assert_eq!(root_redirect.status(), StatusCode::FOUND);
    assert_eq!(root_redirect.headers()[LOCATION], "/hi?ref=qr");
    assert_eq!(root_redirect.headers()[VARY], "Accept-Language, Cookie");

    let nested_redirect = build_locale_prefix_redirect("/deities/shiva", None, &hi);
    assert_eq!(nested_redirect.status(), StatusCode::FOUND);
    assert_eq!(nested_redirect.headers()[LOCATION], "/hi/deities/shiva");
}
