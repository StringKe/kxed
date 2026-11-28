use super::support::Fixture;
use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, SET_COOKIE};
use axum::http::{Request, StatusCode};
use kxed_core::testing::PluginHarness;
use tower::ServiceExt;

async fn issued_cookie(harness: PluginHarness) -> String {
    let mut fixture = Fixture::boot(harness).await;
    let response = fixture
        .running
        .http()
        .unwrap()
        .oneshot(Request::get("/desk").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = response
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap().to_string())
        .find(|value| value.starts_with("kxed_livecell_session="))
        .expect("page issues the livecell session cookie");
    fixture.running.shutdown().await.unwrap();
    cookie
}

fn attributes(cookie: &str) -> Vec<&str> {
    cookie.split(';').skip(1).map(str::trim).collect()
}

#[tokio::test]
async fn the_first_screen_page_is_never_stored_by_the_browser() {
    let mut fixture = Fixture::boot(PluginHarness::new()).await;
    let response = fixture
        .running
        .http()
        .unwrap()
        .oneshot(Request::get("/desk").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_session_cookie_is_secure_by_default() {
    let cookie = issued_cookie(PluginHarness::new()).await;
    assert_eq!(
        attributes(&cookie),
        ["Path=/", "HttpOnly", "SameSite=Lax", "Secure"],
        "{cookie}"
    );
}

#[tokio::test]
async fn plain_http_deployments_can_drop_the_secure_attribute() {
    let harness = PluginHarness::new().config_override("livecell.session_cookie.secure", false);
    let cookie = issued_cookie(harness).await;
    assert_eq!(
        attributes(&cookie),
        ["Path=/", "HttpOnly", "SameSite=Lax"],
        "{cookie}"
    );
}
