//! 请求里多条 Cookie 头、账户偏好不可用与带参数文案的协商结局。

use crate::support::Fixture;
use axum::body::Body;
use axum::extract::Path;
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE};
use axum::http::Request;
use axum::routing::get;
use axum::Router;
use http_body_util::BodyExt;
use kxed_plugins::i18n::{I18nPlugin, MessageArg, RequestLanguage};
use tower::ServiceExt;

async fn current(locale: RequestLanguage) -> String {
    format!("{} {}", locale.locale(), locale.t("greeting"))
}

async fn preferred(locale: RequestLanguage, Path(tag): Path<String>) -> String {
    let locale = locale.prefer(Some(tag.as_str()));
    format!("{} {}", locale.locale(), locale.t("greeting"))
}

async fn items(locale: RequestLanguage, Path(count): Path<i64>) -> String {
    locale.t_with("items", &[("count", MessageArg::from(count))])
}

fn router() -> Router {
    Router::new()
        .route("/current", get(current))
        .route("/preferred/{tag}", get(preferred))
        .route("/items/{count}", get(items))
}

async fn fetch(http: &Router, path: &str, headers: &[(&str, &str)]) -> String {
    let mut request = Request::get(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = http
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(body.to_vec()).unwrap()
}

fn fixture() -> Fixture {
    Fixture::new(&[
        (
            "en",
            "greeting = Hello\nitems = { $count ->\n    [one] One item\n   *[other] { $count } items\n}",
        ),
        ("zh-CN", "greeting = 你好\nitems = { $count } 项"),
    ])
}

/// 浏览器与代理可能把 cookie 拆成多条 `Cookie` 头：按出现顺序取第一条 `kxed_locale`。
#[tokio::test]
async fn the_first_locale_cookie_across_several_cookie_headers_wins() {
    let fixture = fixture();
    let mut running = fixture
        .harness()
        .plugin(I18nPlugin::new())
        .boot_http(router(), None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    let cookie = COOKIE.as_str();
    let split = [(cookie, "theme=dark"), (cookie, "kxed_locale=zh-CN")];
    assert_eq!(fetch(&http, "/current", &split).await, "zh-CN 你好");
    let both = [(cookie, "kxed_locale=en"), (cookie, "kxed_locale=zh-CN")];
    assert_eq!(fetch(&http, "/current", &both).await, "en Hello");
    let spaced = [(cookie, " kxed_locale=zh-CN ; theme=dark")];
    assert_eq!(fetch(&http, "/current", &spaced).await, "zh-CN 你好");
    running.shutdown().await.unwrap();
}

/// 账户偏好不在支持集合或写坏时不报错，落到 `Accept-Language`，再落到默认语言。
#[tokio::test]
async fn an_unusable_account_preference_yields_to_the_request_header() {
    let fixture = fixture();
    let mut running = fixture
        .harness()
        .plugin(I18nPlugin::new())
        .boot_http(router(), None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    let accept = [(ACCEPT_LANGUAGE.as_str(), "zh-CN")];
    assert_eq!(fetch(&http, "/preferred/fr", &accept).await, "zh-CN 你好");
    assert_eq!(
        fetch(&http, "/preferred/not%20a%20tag", &accept).await,
        "zh-CN 你好"
    );
    assert_eq!(fetch(&http, "/preferred/fr", &[]).await, "en Hello");
    assert_eq!(fetch(&http, "/preferred/ZH-cn", &[]).await, "zh-CN 你好");
    running.shutdown().await.unwrap();
}

/// 数字参数按协商出的语言选复数分支；目标语言没有复数分支时直接插值。
#[tokio::test]
async fn number_arguments_select_the_plural_of_the_negotiated_language() {
    let fixture = fixture();
    let mut running = fixture
        .harness()
        .plugin(I18nPlugin::new())
        .boot_http(router(), None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    assert_eq!(fetch(&http, "/items/1", &[]).await, "One item");
    assert_eq!(fetch(&http, "/items/3", &[]).await, "3 items");
    let chinese = [(ACCEPT_LANGUAGE.as_str(), "zh-CN")];
    assert_eq!(fetch(&http, "/items/3", &chinese).await, "3 项");
    running.shutdown().await.unwrap();
}
