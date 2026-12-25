use super::*;
use crate::http::Request;
use crate::http::Router;
use crate::http::body::Body;
use crate::http::header::{COOKIE, SET_COOKIE};
use crate::http::response::Response;
use crate::http::router::get;
use crate::plugin::AppState;
use crate::{ConfigError, ConfigLoader, RequestContext, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

#[test]
fn slugify_handles_ascii_mixed_and_non_ascii_names_deterministically() {
    assert_eq!(slugify_app_name("Acme Shop!"), "acme_shop");
    assert_eq!(slugify_app_name("  ___Acme---Shop___  "), "acme_shop");
    assert_eq!(slugify_app_name(&"a".repeat(40)), "a".repeat(32));
    assert_eq!(
        slugify_app_name(&format!("{}_b", "a".repeat(31))),
        "a".repeat(31)
    );

    let happy = slugify_app_name("开心 Shop");
    let joyful = slugify_app_name("快乐 Shop");
    assert!(happy.starts_with("shop_"), "{happy}");
    assert!(joyful.starts_with("shop_"), "{joyful}");
    assert_ne!(happy, joyful);
    assert_eq!(happy, slugify_app_name("  开心 Shop  "));
    assert!(is_valid_app_slug(&happy));

    let long_mixed = slugify_app_name(&format!("中文 {}", "a".repeat(30)));
    assert_eq!(long_mixed.len(), MAX_APP_SLUG_BYTES);
    assert!(is_valid_app_slug(&long_mixed));

    let zh = slugify_app_name("开心商城");
    let ja = slugify_app_name("ショップ");
    let ar = slugify_app_name("متجر");
    let punct = slugify_app_name("!!!");
    for slug in [&zh, &ja, &ar, &punct] {
        assert!(slug.starts_with("app_"), "{slug}");
        assert_eq!(slug.len(), 12, "{slug}");
        assert!(is_valid_app_slug(slug), "{slug}");
        assert_ne!(slug, "kxed");
    }
    assert_ne!(zh, ja);
    assert_ne!(zh, ar);
    assert_ne!(ja, ar);
}

#[test]
fn format_cookie_name_preserves_rfc6265_security_prefixes() {
    assert_eq!(format_cookie_name(None, "session"), "session");
    assert_eq!(format_cookie_name(Some(""), "session"), "session");
    assert_eq!(format_cookie_name(Some("acme"), "session"), "acme_session");
    assert_eq!(
        format_cookie_name(Some("acme"), "__Host-session"),
        "__Host-acme_session"
    );
    assert_eq!(
        format_cookie_name(Some("acme"), "__Secure-session"),
        "__Secure-acme_session"
    );
    assert_eq!(format_cookie_name(None, "__Host-session"), "__Host-session");
    assert_eq!(
        format_cookie_name(None, "__Secure-session"),
        "__Secure-session"
    );
}

#[test]
fn app_config_validates_name_and_slug_and_prefers_explicit_slug() {
    let both = ConfigLoader::testing()
        .with_override("app.name", "  开心商城  ")
        .unwrap()
        .with_override("app.slug", "custom_app")
        .unwrap()
        .load()
        .unwrap()
        .config::<AppConfig>()
        .unwrap();
    assert_eq!(both.name(), Some("开心商城"));
    assert_eq!(both.slug(), Some("custom_app"));
    assert_eq!(both.cookie_prefix().as_deref(), Some("custom_app"));
    assert_eq!(both.cookie_name("session"), "custom_app_session");
    assert_eq!(
        both.cookie_name("__Host-session"),
        "__Host-custom_app_session"
    );

    let named = ConfigLoader::testing()
        .with_override("app.name", "Acme Shop!")
        .unwrap()
        .load()
        .unwrap()
        .config::<AppConfig>()
        .unwrap();
    assert_eq!(named.cookie_prefix().as_deref(), Some("acme_shop"));

    let empty = ConfigLoader::testing()
        .load()
        .unwrap()
        .config::<AppConfig>()
        .unwrap();
    assert_eq!(empty.cookie_prefix(), None);
    assert_eq!(empty.cookie_name("session"), "session");

    for bad_name in ["", "   ", &"a".repeat(MAX_APP_NAME_BYTES + 1)] {
        let repo = ConfigLoader::testing()
            .with_override("app.name", bad_name)
            .unwrap()
            .load()
            .unwrap();
        assert!(
            matches!(repo.config::<AppConfig>(), Err(ConfigError::Section { .. })),
            "bad name {bad_name:?} must fail"
        );
    }

    for bad_slug in [
        "",
        "_leading",
        "trailing_",
        "Upper",
        "has-dash",
        "has space",
        "中文",
        &"a".repeat(MAX_APP_SLUG_BYTES + 1),
    ] {
        let repo = ConfigLoader::testing()
            .with_override("app.slug", bad_slug)
            .unwrap()
            .load()
            .unwrap();
        assert!(
            matches!(repo.config::<AppConfig>(), Err(ConfigError::Section { .. })),
            "bad slug {bad_slug:?} must fail"
        );
    }
}

fn app_state(key: u8, name: Option<&str>, slug: Option<&str>) -> AppState {
    let mut loader = ConfigLoader::testing()
        .with_override(
            "app.key",
            STANDARD.encode(std::array::from_fn::<u8, MIN_APP_KEY_BYTES, _>(|i| {
                key.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8)
            })),
        )
        .unwrap();
    if let Some(name) = name {
        loader = loader.with_override("app.name", name).unwrap();
    }
    if let Some(slug) = slug {
        loader = loader.with_override("app.slug", slug).unwrap();
    }
    let state = AppState::default();
    state.insert("test", loader.load().unwrap()).unwrap();
    state
}

async fn run_scoped(state: &AppState, path: &str, cookie: Option<&str>) -> Response {
    let router = Router::new()
        .route(
            "/write",
            get(|cookies: Cookies| async move {
                let scoped = cookies.scoped();
                scoped.add(Cookie::new("theme", "dark"));
                scoped.add_signed(Cookie::new("uid", "42"))?;
                scoped.add_private(Cookie::new("__Host-cart", "sku-9"))?;
                cookies.add(Cookie::new("raw_cookie", "plain"));
                Ok::<_, AppErr>(scoped.prefix().unwrap_or("-").to_owned())
            }),
        )
        .route(
            "/read",
            get(|cookies: Cookies| async move {
                let scoped = cookies.scoped();
                let val = |cookie: Option<Cookie<'static>>| {
                    cookie.map_or("-".to_owned(), |cookie| cookie.value().to_owned())
                };
                format!(
                    "{}|{}|{}|{}|{}",
                    val(scoped.get("theme")),
                    val(scoped.get_signed("uid")),
                    val(scoped.get_private("__Host-cart")),
                    val(cookies.get("raw_cookie")),
                    val(cookies.get("theme")),
                )
            }),
        )
        .route(
            "/forget",
            get(|cookies: Cookies| async move {
                cookies.scoped().remove("theme");
                "ok"
            }),
        )
        .layer(CookieLayer);
    let mut req = Request::get(path);
    if let Some(cookie) = cookie {
        req = req.header(COOKIE, cookie);
    }
    let mut req = req.body(Body::empty()).unwrap();
    req.extensions_mut()
        .insert(RequestContext::new("req", state.clone()));
    router.call_oneshot(req).await
}

#[tokio::test]
async fn scoped_cookies_prefix_names_and_keep_raw_cookies_unchanged() {
    let state = app_state(1, Some("Acme Shop!"), None);
    let written = run_scoped(&state, "/write", None).await;
    assert_eq!(written.status(), StatusCode::OK);
    let set_cookies: Vec<String> = written
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap().to_owned())
        .collect();
    assert!(
        set_cookies
            .iter()
            .any(|c| c.starts_with("acme_shop_theme="))
    );
    assert!(set_cookies.iter().any(|c| c.starts_with("acme_shop_uid=")));
    assert!(
        set_cookies
            .iter()
            .any(|c| c.starts_with("__Host-acme_shop_cart="))
    );
    assert!(set_cookies.iter().any(|c| c.starts_with("raw_cookie=")));

    let echoed = set_cookies
        .iter()
        .map(|header| header.split(';').next().unwrap())
        .collect::<Vec<_>>()
        .join("; ");
    let read = run_scoped(&state, "/read", Some(&echoed)).await;
    let body = String::from_utf8(
        crate::http::body::to_bytes(read.into_body(), 4_096)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert_eq!(body, "dark|42|sku-9|plain|-");

    let other_app = app_state(1, None, Some("other_app"));
    let cross = run_scoped(&other_app, "/read", Some(&echoed)).await;
    let cross_body = String::from_utf8(
        crate::http::body::to_bytes(cross.into_body(), 4_096)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert_eq!(cross_body, "-|-|-|plain|-");

    let forgot = run_scoped(&state, "/forget", Some("acme_shop_theme=dark")).await;
    let removed = forgot.headers()[SET_COOKIE].to_str().unwrap();
    assert!(
        removed.starts_with("acme_shop_theme=;") && removed.contains("Max-Age=0"),
        "{removed}"
    );
}

#[test]
fn app_namespace_and_redis_or_mq_prefixes_are_deterministic_and_collision_free() {
    assert_eq!(format_prefixed_name(None, ":", "otp"), "kxed:otp");
    assert_eq!(format_prefixed_name(Some(""), "-", "orders"), "kxed-orders");
    assert_eq!(
        format_prefixed_name(Some("acme_shop"), ":", "push:"),
        "acme_shop:push:"
    );

    let unset = ConfigLoader::testing()
        .load()
        .unwrap()
        .config::<AppConfig>()
        .unwrap();
    assert_eq!(unset.effective_slug(), None);
    assert_eq!(unset.namespace("kxed"), "kxed");
    assert_eq!(unset.namespace("default"), "default");
    assert_eq!(unset.redis_prefix("otp"), "kxed:otp");
    assert_eq!(unset.prefixed_key("-", "orders"), "kxed-orders");

    let acme = ConfigLoader::testing()
        .with_override("app.name", "Acme Shop!")
        .unwrap()
        .load()
        .unwrap()
        .config::<AppConfig>()
        .unwrap();
    assert_eq!(acme.effective_slug().as_deref(), Some("acme_shop"));
    assert_eq!(acme.namespace("kxed"), "acme_shop");
    assert_eq!(acme.redis_prefix("sm"), "acme_shop:sm");
    assert_eq!(acme.prefixed_key("-", "consumer"), "acme_shop-consumer");

    let shop_a = ConfigLoader::testing()
        .with_override("app.name", "开心商城")
        .unwrap()
        .load()
        .unwrap()
        .config::<AppConfig>()
        .unwrap();
    let shop_b = ConfigLoader::testing()
        .with_override("app.name", "快乐商城")
        .unwrap()
        .load()
        .unwrap()
        .config::<AppConfig>()
        .unwrap();
    assert_ne!(shop_a.namespace("kxed"), shop_b.namespace("kxed"));
    assert_ne!(shop_a.redis_prefix("otp"), shop_b.redis_prefix("otp"));
    assert_ne!(
        shop_a.prefixed_key("-", "topic"),
        shop_b.prefixed_key("-", "topic")
    );
    assert!(shop_a.redis_prefix("otp").starts_with("app_"));
    assert!(shop_a.redis_prefix("otp").ends_with(":otp"));
}
