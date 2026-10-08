use crate::support::Fixture;
use axum::body::Body;
use axum::extract::Path;
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE};
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::AppErr;
use kxed_plugin_i18n::{I18nPlugin, MessageArg, RequestLocale};
use tower::ServiceExt;

async fn greeting(locale: RequestLocale) -> String {
    format!("{} {}", locale.locale(), locale.t("greeting"))
}

async fn room(locale: RequestLocale, Path(room): Path<String>) -> Result<String, AppErr> {
    let room = MessageArg::from(room);
    Err(AppErr::new(
        StatusCode::NOT_FOUND,
        locale.t_with("room-not-found", &[("room", room)]),
    )
    .with_code("room_not_found"))
}

async fn preferred(locale: RequestLocale) -> String {
    locale.prefer(Some("zh-CN")).t("greeting")
}

fn router() -> Router {
    Router::new()
        .route("/greeting", get(greeting))
        .route("/rooms/{room}", get(room))
        .route("/preferred", get(preferred))
}

async fn fetch(http: &Router, path: &str, headers: &[(&str, &str)]) -> (StatusCode, String) {
    let mut request = Request::get(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = http
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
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

#[tokio::test]
async fn a_handler_without_the_plugin_answers_a_coded_500() {
    let fixture = Fixture::standard();
    let mut running = fixture.harness().boot_http(router(), None).await.unwrap();
    let http = running.http().unwrap();
    let (status, body) = fetch(&http, "/greeting", &[]).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["error"], "state_missing");
    running.shutdown().await.unwrap();
}
