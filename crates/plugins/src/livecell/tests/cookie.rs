use super::support::Fixture;
use kxed_core::http::body::Body;
use kxed_core::http::header::{CACHE_CONTROL, SET_COOKIE};
use kxed_core::http::{Request, StatusCode};
use kxed_core::testing::PluginHarness;

async fn issued_cookie(harness: PluginHarness) -> String {
    Box::pin(issued_cookie_inner(harness)).await
}

async fn issued_cookie_inner(harness: PluginHarness) -> String {
    let mut fixture = Fixture::boot(harness).await;
    let response = fixture
        .running
        .http()
        .unwrap()
        .call_oneshot(Request::get("/desk").body(Body::empty()).unwrap())
        .await;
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
        .call_oneshot(Request::get("/desk").body(Body::empty()).unwrap())
        .await;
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

#[tokio::test]
async fn http_app_url_omits_secure_unless_explicitly_overridden() {
    let auto_http = PluginHarness::new().config_override("app.url", "http://192.168.1.10:3000");
    let cookie = issued_cookie(auto_http).await;
    assert_eq!(
        attributes(&cookie),
        ["Path=/", "HttpOnly", "SameSite=Lax"],
        "{cookie}"
    );

    let explicit_secure = PluginHarness::new()
        .config_override("app.url", "http://192.168.1.10:3000")
        .config_override("livecell.session_cookie.secure", true);
    let cookie = issued_cookie(explicit_secure).await;
    assert_eq!(
        attributes(&cookie),
        ["Path=/", "HttpOnly", "SameSite=Lax", "Secure"],
        "{cookie}"
    );
}
