//! `livecell.i18n.*` 的配置合同与请求侧行为：来源优先级、非法 locale 让启动失败、
//! 首屏 `<html lang>`、切换 action 写 cookie 与重挂后沿用新语言。

use axum::body::{to_bytes, Body};
use axum::http::{header, Request, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::ConfigLoader;
use kxed_plugin_livecell::{
    Catalog, ComponentEvent, EventCtx, Html, LiveComponent, LiveResult, LivecellConfig,
    LivecellPlugin, Locale, RenderCtx, RequestLanguage, Text,
};
use serde_json::{json, Value};
use tower::ServiceExt;

struct Greeting;

impl LiveComponent for Greeting {
    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        Html::text(&ctx.t("greeting"))
    }
}

fn catalog() -> Catalog {
    Catalog::builder()
        .add_ftl("en", "greeting = Hello")
        .unwrap()
        .add_ftl("zh-CN", "greeting = 你好")
        .unwrap()
        .add_ftl(
            "ja",
            "greeting = こんにちは\nlivecell-expired-title = ページの有効期限が切れました",
        )
        .unwrap()
        .build()
}

fn plugin() -> LivecellPlugin {
    LivecellPlugin::new()
        .with_catalog(catalog())
        .page("/hello", || Greeting)
        .unwrap()
}

async fn boot(overrides: &[(&str, Value)]) -> Result<RunningPluginHarness, String> {
    let mut harness = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .config_override("livecell.i18n.supported", json!(["en", "zh-CN"]));
    for (path, value) in overrides {
        harness = harness.config_override(path, value.clone());
    }
    harness
        .plugin(plugin())
        .boot_http(Router::new(), None)
        .await
        .map_err(|error| error.to_string())
}

async fn send(router: &Router, request: Request<Body>) -> (StatusCode, Vec<String>, String) {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let cookies = response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap().to_string())
        .collect();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, cookies, String::from_utf8(body.to_vec()).unwrap())
}

fn first_screen(headers: &[(header::HeaderName, &str)]) -> Request<Body> {
    let mut request = Request::get("/hello");
    for (name, value) in headers {
        request = request.header(name, *value);
    }
    request.body(Body::empty()).unwrap()
}

#[test]
fn configured_locales_follow_source_precedence_and_environment_text() {
    let load = |defaults: &[(&str, Value)], overrides: &[(&str, Value)]| {
        let mut loader = ConfigLoader::testing();
        for (path, value) in defaults {
            loader = loader.with_default(path, value.clone()).unwrap();
        }
        for (path, value) in overrides {
            loader = loader.with_override(path, value.clone()).unwrap();
        }
        let section = loader.load().unwrap().config::<LivecellConfig>().unwrap();
        section.i18n().locales().unwrap()
    };
    let (default, supported) = load(&[], &[]);
    assert_eq!((default.as_str(), supported.len()), ("en", 1));
    let (default, supported) = load(
        &[
            ("livecell.i18n.default_locale", json!("en")),
            ("livecell.i18n.supported", json!(["en", "fr"])),
        ],
        &[
            ("livecell.i18n.default_locale", json!("zh-CN")),
            ("livecell.i18n.supported", json!("en, zh-CN")),
        ],
    );
    assert_eq!(default, Locale::parse("zh-CN").unwrap());
    assert_eq!(
        supported,
        vec![Locale::en(), Locale::parse("zh-CN").unwrap()]
    );
}

#[tokio::test]
async fn an_invalid_or_uncatalogued_locale_fails_the_boot() {
    for overrides in [
        vec![("livecell.i18n.default_locale", json!("not a tag!"))],
        vec![("livecell.i18n.supported", json!(["en", "zh-CN", "fr"]))],
        vec![("livecell.i18n.default_locale", json!("fr"))],
    ] {
        let booted = boot(&overrides).await;
        assert!(booted.is_err(), "{overrides:?}");
    }
}

/// 预检与 build 共用同一判定：部署注入目录里没有的语言时，`config check` 就要失败。
#[test]
fn the_config_check_rejects_a_locale_without_a_catalog() {
    let probe = |supported: Value| {
        let repository = ConfigLoader::testing()
            .with_override("livecell.forward.enabled", json!("false"))
            .unwrap()
            .with_override("livecell.i18n.supported", supported)
            .unwrap()
            .load()
            .unwrap();
        ProcessLocalProbe::new(repository, Vec::new())
    };
    plugin()
        .check_config(&probe(json!(["en", "zh-CN"])))
        .expect("every supported locale has a catalog");
    let error = plugin()
        .check_config(&probe(json!("en,zh-CN,fr")))
        .expect_err("fr has no catalog")
        .to_string();
    assert!(
        error.contains("livecell.i18n") && error.contains("fr"),
        "{error}"
    );
    let bare = LivecellPlugin::new().page("/hello", || Greeting).unwrap();
    assert!(bare.check_config(&probe(json!(["en"]))).is_ok());
    let missing = bare
        .check_config(&probe(json!(["en", "fr"])))
        .expect_err("fr has no catalog")
        .to_string();
    assert!(missing.contains("with_messages"), "{missing}");
    // 开了 sdui 的 plugin 不接线也装组件库内置的 en 与 zh-CN。
    let builtin = bare
        .check_config(&probe(json!(["en", "zh-CN"])))
        .err()
        .map(|error| error.to_string());
    assert_eq!(builtin.is_none(), cfg!(feature = "sdui"), "{builtin:?}");
}

/// 预检拒绝的同一份配置让启动按配置错误失败。
#[tokio::test]
async fn a_locale_without_a_catalog_fails_startup_as_a_configuration_error() {
    let error = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .config_override("livecell.i18n.supported", json!(["en", "zh-CN", "fr"]))
        .plugin(plugin())
        .boot()
        .await
        .err()
        .expect("startup fails closed");
    assert!(error.is_configuration(), "{error}");
    assert!(error.to_string().contains("livecell.i18n"), "{error}");
}

#[tokio::test]
async fn the_first_screen_writes_the_negotiated_lang() {
    let mut running = boot(&[]).await.unwrap();
    let router = running.http().unwrap();
    let (_, _, html) = send(&router, first_screen(&[])).await;
    assert!(html.contains("<html lang=\"en\">"), "{html}");
    assert!(html.contains("Hello"), "{html}");
    let chinese = [(header::ACCEPT_LANGUAGE, "zh-CN,zh;q=0.9,en;q=0.5")];
    let (_, _, html) = send(&router, first_screen(&chinese)).await;
    assert!(html.contains("<html lang=\"zh-CN\">"), "{html}");
    assert!(html.contains("你好"), "{html}");
    let chosen = [
        (header::ACCEPT_LANGUAGE, "zh-CN"),
        (header::COOKIE, "theme=dark; kxed_locale=en"),
    ];
    let (_, _, html) = send(&router, first_screen(&chosen)).await;
    assert!(
        html.contains("<html lang=\"en\">"),
        "the cookie outranks Accept-Language"
    );
    running.shutdown().await.unwrap();
}

/// 应用目录里第三种语言的 `livecell-*` 条目进入首屏 page root，没写的项回到内置英文。
#[tokio::test]
async fn an_application_catalog_supplies_runtime_notice_copy_for_a_third_language() {
    let supported = ("livecell.i18n.supported", json!(["en", "zh-CN", "ja"]));
    let mut running = boot(&[supported]).await.unwrap();
    let router = running.http().unwrap();
    let japanese = [(header::ACCEPT_LANGUAGE, "ja")];
    let (_, _, html) = send(&router, first_screen(&japanese)).await;
    assert!(html.contains("<html lang=\"ja\">"), "{html}");
    assert!(
        html.contains("data-livecell-expired-title=\"ページの有効期限が切れました\""),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-leave-stay=\"Stay on page\""),
        "{html}"
    );
    running.shutdown().await.unwrap();
}

/// handler 的 `RequestLanguage` 与首屏同一协商：cookie 优先于请求头，目录里有、`livecell.i18n.supported` 没列的语言回到默认值。
#[tokio::test]
async fn a_handler_request_language_negotiates_like_the_first_screen() {
    async fn greeting(language: RequestLanguage) -> String {
        let text = Text::msg("greeting");
        format!("{} {}", language.locale(), text.resolve(&language))
    }
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .config_override("livecell.i18n.supported", json!(["en", "zh-CN"]))
        .plugin(plugin())
        .boot_http(Router::new().route("/api/greeting", get(greeting)), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let cases: [(&[(header::HeaderName, &str)], &str); 3] = [
        (&[(header::ACCEPT_LANGUAGE, "zh-CN")], "zh-CN 你好"),
        (&[(header::ACCEPT_LANGUAGE, "ja")], "en Hello"),
        (
            &[
                (header::ACCEPT_LANGUAGE, "zh-CN"),
                (header::COOKIE, "kxed_locale=en"),
            ],
            "en Hello",
        ),
    ];
    for (headers, expected) in cases {
        let mut request = Request::get("/api/greeting");
        for (name, value) in headers {
            request = request.header(name, *value);
        }
        let (status, _, body) = send(&router, request.body(Body::empty()).unwrap()).await;
        assert_eq!(
            (status, body.as_str()),
            (StatusCode::OK, expected),
            "{headers:?}"
        );
    }
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_switch_action_writes_the_cookie_and_a_remount_keeps_the_locale() {
    let mut running = boot(&[("livecell.recovery", json!("true"))]).await.unwrap();
    let router = running.http().unwrap();
    let switch = |locale: &str| {
        Request::post("/_livecell/locale")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "locale": locale }).to_string()))
            .unwrap()
    };
    let (status, cookies, body) = send(&router, switch("zh-cn")).await;
    assert_eq!(status, StatusCode::OK);
    let switched = serde_json::from_str::<Value>(&body).unwrap();
    assert_eq!(switched["locale"], "zh-CN", "{body}");
    assert_eq!(switched["remount"], true, "{body}");
    // 原地重挂不重画 page root，响应带回新语言的提示文案由浏览器写回。
    assert_eq!(switched["notices"]["expired-title"], "页面已失效", "{body}");
    assert_eq!(switched["notices"]["leave-stay"], "留在此页", "{body}");
    assert_eq!(switched["notices"].as_object().unwrap().len(), 16, "{body}");
    let cookie = cookies
        .iter()
        .find(|cookie| cookie.starts_with("kxed_locale=zh-CN;"))
        .expect("the switch writes kxed_locale");
    assert!(cookie.contains("SameSite=Lax"), "{cookie}");
    for rejected in ["fr", "not a tag!"] {
        let (status, cookies, _) = send(&router, switch(rejected)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{rejected}");
        assert!(cookies.is_empty(), "{rejected}");
    }
    let malformed = Request::post("/_livecell/locale")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{"))
        .unwrap();
    let (status, cookies, body) = send(&router, malformed).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["error"],
        "invalid_json"
    );
    assert!(cookies.is_empty());

    let remount = json!({
        "version": 1, "connection": "c", "page": format!("{:032x}", 1), "csrf": "x",
        "revision": 0, "event_id": "r1", "kind": "remount", "target": "/hello",
        "updates": [], "calls": [],
    });
    let request = Request::post("/_livecell")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT_LANGUAGE, "en")
        .header(header::COOKIE, "kxed_locale=zh-CN")
        .body(Body::from(remount.to_string()))
        .unwrap();
    let (status, _, body) = send(&router, request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body.contains("你好"),
        "the remount renders in the switched locale: {body}"
    );
    running.shutdown().await.unwrap();
}
