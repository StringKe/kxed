use crate::support::Fixture;
use axum::body::Body;
use axum::extract::Path;
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE, SET_COOKIE};
use axum::http::request::Builder as RequestBuilder;
use axum::http::{Request, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::AppErr;
use kxed_plugin_i18n::{
    render_metrics, I18n, I18nPlugin, Locale, LocaleCookie, MessageArg, RequestLanguage,
    MAX_ACCEPT_LANGUAGE_BYTES,
};
use tower::ServiceExt;

async fn greeting(locale: RequestLanguage) -> String {
    format!("{} {}", locale.locale(), locale.t("greeting"))
}

async fn room(locale: RequestLanguage, Path(room): Path<String>) -> Result<String, AppErr> {
    let room = MessageArg::from(room);
    Err(AppErr::new(
        StatusCode::NOT_FOUND,
        locale.t_with("room-not-found", &[("room", room)]),
    )
    .with_code("room_not_found"))
}

async fn preferred(locale: RequestLanguage) -> String {
    locale.prefer(Some("zh-CN")).t("greeting")
}

async fn switch(
    locale: RequestLanguage,
    Path(tag): Path<String>,
) -> Result<(LocaleCookie, String), StatusCode> {
    let cookie = locale
        .switch_cookie(&tag, true)
        .ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    let chosen = cookie.locale().to_string();
    Ok((cookie, chosen))
}

async fn switch_plain(
    locale: RequestLanguage,
    Path(tag): Path<String>,
) -> Result<(LocaleCookie, StatusCode), StatusCode> {
    let cookie = locale
        .switch_cookie(&tag, false)
        .ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    Ok((cookie, StatusCode::NO_CONTENT))
}

fn router() -> Router {
    Router::new()
        .route("/greeting", get(greeting))
        .route("/rooms/{room}", get(room))
        .route("/preferred", get(preferred))
        .route("/locale/{tag}", post(switch))
        .route("/plain-locale/{tag}", post(switch_plain))
}

async fn send(http: &Router, request: RequestBuilder, headers: &[(&str, &str)]) -> Response {
    let mut request = request;
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    http.clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn fetch(http: &Router, path: &str, headers: &[(&str, &str)]) -> (StatusCode, String) {
    let response = send(http, Request::get(path), headers).await;
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

#[tokio::test]
async fn handlers_answer_in_the_negotiated_language() {
    let fixture = Fixture::standard();
    let mut running = fixture
        .harness()
        .plugin(I18nPlugin::new())
        .boot_http(router(), None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    let accept = ACCEPT_LANGUAGE.as_str();
    let cookie = COOKIE.as_str();

    assert_eq!(fetch(&http, "/greeting", &[]).await.1, "en Hello");
    let chinese = fetch(&http, "/greeting", &[(accept, "zh-CN,zh;q=0.9,en;q=0.5")]).await;
    assert_eq!(chinese.1, "zh-CN 你好");
    let unsupported = fetch(&http, "/greeting", &[(accept, "fr-FR,de;q=0.5")]).await;
    assert_eq!(unsupported.1, "en Hello");
    let headers = [(accept, "zh-CN"), (cookie, "theme=dark; kxed_locale=en")];
    let chosen = fetch(&http, "/greeting", &headers).await;
    assert_eq!(chosen.1, "en Hello", "the cookie beats Accept-Language");

    let (status, body) = fetch(&http, "/rooms/lobby", &[(accept, "zh-CN")]).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["error"], "room_not_found");
    assert_eq!(body["message"], "房间 lobby 不存在");

    assert_eq!(
        fetch(&http, "/preferred", &[(accept, "en")]).await.1,
        "你好"
    );
    let pinned = fetch(&http, "/preferred", &[(cookie, "kxed_locale=en")]).await;
    assert_eq!(
        pinned.1, "Hello",
        "an explicit cookie still beats the account preference"
    );
    running.shutdown().await.unwrap();
}

/// 请求头按 q 值排序；写坏的 cookie、超长的请求头都落到下一个来源，不报错。
#[tokio::test]
async fn weights_malformed_cookies_and_oversized_headers_fall_through() {
    let fixture = Fixture::standard();
    let mut running = fixture
        .harness()
        .plugin(I18nPlugin::new())
        .boot_http(router(), None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    let accept = ACCEPT_LANGUAGE.as_str();
    let cookie = COOKIE.as_str();
    let weighted = fetch(&http, "/greeting", &[(accept, "en;q=0.4, zh-CN;q=0.8")]).await;
    assert_eq!(weighted.1, "zh-CN 你好");
    let refused = fetch(&http, "/greeting", &[(accept, "zh-CN;q=0, en;q=0.2")]).await;
    assert_eq!(refused.1, "en Hello");
    for bad in ["kxed_locale=not a tag!", "kxed_locale=", "kxed_locale=fr"] {
        let headers = [(accept, "zh-CN"), (cookie, bad)];
        assert_eq!(
            fetch(&http, "/greeting", &headers).await.1,
            "zh-CN 你好",
            "{bad}"
        );
    }
    let oversized = format!("zh-CN,{}", "x".repeat(MAX_ACCEPT_LANGUAGE_BYTES));
    let ignored = fetch(&http, "/greeting", &[(accept, oversized.as_str())]).await;
    assert_eq!(ignored.1, "en Hello");
    let preferred = fetch(&http, "/preferred", &[(cookie, "kxed_locale=fr")]).await;
    assert_eq!(
        preferred.1, "你好",
        "an unsupported cookie yields to the account preference"
    );
    running.shutdown().await.unwrap();
}

/// 切换入口只写可协商集合里的语言，写下的 cookie 在下一次请求里胜过请求头。
#[tokio::test]
async fn switch_cookie_writes_a_supported_locale_that_wins_the_next_request() {
    let fixture = Fixture::standard();
    let mut running = fixture
        .harness()
        .plugin(I18nPlugin::new())
        .boot_http(router(), None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    let switched = send(&http, Request::post("/locale/zh-cn"), &[]).await;
    assert_eq!(switched.status(), StatusCode::OK);
    let set_cookie = switched.headers()[SET_COOKIE].to_str().unwrap().to_owned();
    assert_eq!(
        set_cookie,
        "kxed_locale=zh-CN; Path=/; Max-Age=31536000; HttpOnly; SameSite=Lax; Secure"
    );
    let pair = set_cookie.split(';').next().unwrap();
    let headers = [(ACCEPT_LANGUAGE.as_str(), "en"), (COOKIE.as_str(), pair)];
    assert_eq!(fetch(&http, "/greeting", &headers).await.1, "zh-CN 你好");
    for tag in ["fr", "not a tag"] {
        let path = format!("/locale/{}", tag.replace(' ', "%20"));
        let rejected = send(&http, Request::post(path.as_str()), &[]).await;
        assert_eq!(rejected.status(), StatusCode::UNPROCESSABLE_ENTITY, "{tag}");
        assert!(rejected.headers().get(SET_COOKIE).is_none());
    }
    let plain = send(&http, Request::post("/plain-locale/en"), &[]).await;
    assert_eq!(plain.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        plain.headers()[SET_COOKIE].to_str().unwrap(),
        "kxed_locale=en; Path=/; Max-Age=31536000; HttpOnly; SameSite=Lax",
        "plain HTTP deployments get a cookie without Secure"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn missing_keys_are_counted_per_requested_locale_for_metrics() {
    assert_eq!(
        render_metrics(None),
        "# HELP kxed_i18n_missing_total HTTP message keys answered as the key itself because no catalog defines them, by requested locale.\n# TYPE kxed_i18n_missing_total counter\n# HELP kxed_i18n_format_error_total HTTP messages that Fluent formatted with errors such as a missing argument or an unknown function, by the locale defining the message.\n# TYPE kxed_i18n_format_error_total counter\n"
    );
    let fixture = Fixture::standard();
    let mut running = fixture
        .harness()
        .plugin(I18nPlugin::new())
        .boot()
        .await
        .unwrap();
    let i18n = running.require_state::<I18n>().unwrap();
    let zh = Locale::parse("zh-CN").unwrap();
    assert_eq!(i18n.t(&zh, "absent"), "absent");
    assert_eq!(i18n.t(&zh, "absent"), "absent");
    assert_eq!(i18n.t(&zh, "greeting"), "你好");
    assert_eq!(i18n.t(&zh, "room-not-found"), "房间 {$room} 不存在");
    let rendered = render_metrics(Some(i18n.as_ref()));
    assert!(
        rendered.contains("kxed_i18n_missing_total{locale=\"zh-CN\"} 2\n"),
        "{rendered}"
    );
    assert!(
        rendered.ends_with("kxed_i18n_format_error_total{locale=\"zh-CN\"} 1\n"),
        "{rendered}"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_handler_without_the_plugin_answers_a_coded_500() {
    let fixture = Fixture::standard();
    let mut running = fixture.harness().boot_http(router(), None).await.unwrap();
    let http = running.http().unwrap();
    let (status, body) = fetch(&http, "/greeting", &[]).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["error"], "state_not_registered");
    running.shutdown().await.unwrap();
}
