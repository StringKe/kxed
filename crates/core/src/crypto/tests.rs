use super::cookies::{sealed_value, signed_value};
use super::key::AppKeyRing;
use super::*;
use crate::http::Request;
use crate::http::Router;
use crate::http::body::Body;
use crate::http::header::{COOKIE, SET_COOKIE};
use crate::http::response::Response;
use crate::http::router::get;
use crate::plugin::AppState;
use crate::{AppErrCode, ConfigLoader, RequestContext, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

fn state(key: Option<u8>) -> AppState {
    state_at(key, None)
}

fn state_at(key: Option<u8>, url: Option<&str>) -> AppState {
    let mut loader = ConfigLoader::testing();
    if let Some(byte) = key {
        loader = loader
            .with_override(
                "app.key",
                STANDARD.encode(std::array::from_fn::<u8, MIN_APP_KEY_BYTES, _>(|i| {
                    byte.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8)
                })),
            )
            .unwrap();
    }
    if let Some(url) = url {
        loader = loader.with_override("app.url", url).unwrap();
    }
    let state = AppState::default();
    state.insert("test", loader.load().unwrap()).unwrap();
    state
}

async fn write(cookies: Cookies) -> Result<&'static str, AppErr> {
    cookies.add(Cookie::new("theme", "dark mode"));
    cookies.add_signed(Cookie::new("uid", "42"))?;
    cookies.add_private(Cookie::new("cart", "sku-7"))?;
    Ok("written")
}

async fn read(cookies: Cookies) -> String {
    let value = |cookie: Option<Cookie<'static>>| {
        cookie.map_or("-".to_owned(), |cookie| cookie.value().to_owned())
    };
    format!(
        "{}|{}|{}|{}",
        value(cookies.get("theme")),
        value(cookies.get_signed("uid")),
        value(cookies.get_private("cart")),
        value(cookies.get_private("uid")),
    )
}

async fn forget(cookies: Cookies) -> &'static str {
    cookies.remove("theme");
    "forgotten"
}

async fn insecure(cookies: Cookies) -> &'static str {
    cookies.add(Cookie::build(("plain", "1")).secure(false));
    "written"
}

async fn remember(cookies: Cookies) -> Result<&'static str, AppErr> {
    let minute = cookie::time::Duration::seconds(60);
    cookies.add_signed(Cookie::build(("uid", "42")).max_age(minute))?;
    cookies.add_private(Cookie::build(("cart", "sku-7")).max_age(minute))?;
    Ok("remembered")
}

fn routes() -> Router {
    Router::new()
        .route("/write", get(write))
        .route("/read", get(read))
        .route("/forget", get(forget))
        .route("/insecure", get(insecure))
        .route("/remember", get(remember))
        .layer(CookieLayer)
}

async fn call(state: &AppState, path: &str, cookie: Option<&str>) -> Response {
    let mut request = Request::get(path);
    if let Some(cookie) = cookie {
        request = request.header(COOKIE, cookie);
    }
    let mut request = request.body(Body::empty()).unwrap();
    request
        .extensions_mut()
        .insert(RequestContext::new("request", state.clone()));
    routes().call_oneshot(request).await
}

fn set_cookies(response: &Response) -> Vec<String> {
    response
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap().to_owned())
        .collect()
}

/// 浏览器回送时只带 `name=value`。
fn echo(set_cookies: &[String]) -> String {
    set_cookies
        .iter()
        .map(|header| header.split(';').next().unwrap())
        .collect::<Vec<_>>()
        .join("; ")
}

async fn body(response: Response) -> String {
    let bytes = crate::http::body::to_bytes(response.into_body(), 4_096)
        .await
        .unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn cookies_written_in_a_handler_round_trip_through_the_browser() {
    let state = state(Some(1));
    let written = call(&state, "/write", None).await;
    assert_eq!(written.status(), StatusCode::OK);
    let headers = set_cookies(&written);
    assert_eq!(headers.len(), 3, "{headers:?}");
    for header in &headers {
        assert!(
            header.contains("Path=/")
                && header.contains("HttpOnly")
                && header.contains("SameSite=Lax"),
            "{header}"
        );
    }
    assert!(
        !headers.iter().any(|header| header.contains("sku-7")),
        "{headers:?}"
    );
    let echoed = echo(&headers);
    assert_eq!(
        body(call(&state, "/read", Some(&echoed)).await).await,
        "dark mode|42|sku-7|-"
    );
}

#[tokio::test]
async fn cookies_are_secure_unless_app_url_is_plain_http_or_the_handler_says_otherwise() {
    let secure = set_cookies(&call(&state(Some(1)), "/write", None).await);
    assert!(
        secure.iter().all(|header| header.contains("; Secure")),
        "{secure:?}"
    );
    let https = state_at(Some(1), Some("https://app.example.com"));
    let headers = set_cookies(&call(&https, "/write", None).await);
    assert!(
        headers.iter().all(|header| header.contains("; Secure")),
        "{headers:?}"
    );
    let plain = state_at(Some(1), Some("http://localhost:8080"));
    let headers = set_cookies(&call(&plain, "/write", None).await);
    assert!(
        headers.iter().all(|header| !header.contains("Secure")),
        "{headers:?}"
    );
    let explicit = set_cookies(&call(&state(Some(1)), "/insecure", None).await);
    assert!(
        explicit.len() == 1 && !explicit[0].contains("Secure"),
        "{explicit:?}"
    );
}

#[tokio::test]
async fn signed_and_private_values_carry_their_expiry() {
    let state = state(Some(1));
    let raw: [u8; MIN_APP_KEY_BYTES] =
        std::array::from_fn(|i| 1u8.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8));
    let keys = AppKeyRing::new(AppKey::from_bytes(&raw).unwrap(), None);
    let now = super::signer::unix_now();
    let expired = format!(
        "uid={}; cart={}",
        signed_value(&keys, "uid", "42", now - 1),
        sealed_value(&keys, "cart", "sku-7", now - 1).unwrap()
    );
    assert_eq!(
        body(call(&state, "/read", Some(&expired)).await).await,
        "-|-|-|-"
    );
    let live = format!(
        "uid={}; cart={}",
        signed_value(&keys, "uid", "42", now + 3_600),
        sealed_value(&keys, "cart", "sku-7", now + 3_600).unwrap()
    );
    assert_eq!(
        body(call(&state, "/read", Some(&live)).await).await,
        "-|42|sku-7|-"
    );
    let extended = signed_value(&keys, "uid", "42", now + 3_600).replacen(
        &format!(".{}.", now + 3_600),
        &format!(".{}.", now + 7_200),
        1,
    );
    assert_eq!(
        body(call(&state, "/read", Some(&format!("uid={extended}"))).await).await,
        "-|-|-|-"
    );

    let written = set_cookies(&call(&state, "/remember", None).await);
    let echoed = echo(&written);
    let uid = echoed
        .split("; ")
        .find_map(|pair| pair.strip_prefix("uid="))
        .unwrap();
    let expires: u64 = uid.split('.').nth(1).unwrap().parse().unwrap();
    assert!(
        (now + 60..=now + 62).contains(&expires),
        "{expires} vs {now}"
    );
    assert_eq!(
        body(call(&state, "/read", Some(&echoed)).await).await,
        "-|42|sku-7|-"
    );
}

#[tokio::test]
async fn cookies_reject_tampering_moved_values_and_foreign_keys() {
    let state = state(Some(1));
    let echoed = echo(&set_cookies(&call(&state, "/write", None).await));
    let tampered = echoed.replace(".42", ".43");
    assert_eq!(
        body(call(&state, "/read", Some(&tampered)).await).await,
        "dark mode|-|sku-7|-"
    );
    let cart = echoed
        .split("; ")
        .find(|pair| pair.starts_with("cart="))
        .unwrap();
    let moved = format!("uid={}", cart.trim_start_matches("cart="));
    assert_eq!(
        body(call(&state, "/read", Some(&moved)).await).await,
        "-|-|-|-"
    );
    let foreign = self::state(Some(2));
    assert_eq!(
        body(call(&foreign, "/read", Some(&echoed)).await).await,
        "dark mode|-|-|-"
    );
}

#[tokio::test]
async fn removing_a_request_cookie_sends_a_removal() {
    let state = state(Some(1));
    let removed = set_cookies(&call(&state, "/forget", Some("theme=dark")).await);
    assert_eq!(removed.len(), 1, "{removed:?}");
    assert!(
        removed[0].starts_with("theme=;") && removed[0].contains("Max-Age=0"),
        "{removed:?}"
    );
}

#[tokio::test]
async fn cookies_without_app_key_or_layer_fail_closed() {
    let unkeyed = state(None);
    let response = call(&unkeyed, "/write", None).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        response
            .extensions()
            .get::<AppErrCode>()
            .map(AppErrCode::as_str),
        Some("app_key_missing")
    );
    assert_eq!(
        body(call(&unkeyed, "/read", Some("uid=x.42")).await).await,
        "-|-|-|-"
    );

    let bare = Router::new().route("/read", get(read));
    let response = bare
        .call_oneshot(Request::get("/read").body(Body::empty()).unwrap())
        .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        response
            .extensions()
            .get::<AppErrCode>()
            .map(AppErrCode::as_str),
        Some("cookies_unavailable")
    );
    let (mut parts, ()) = Request::get("/read").body(()).unwrap().into_parts();
    let Err(missing) = <Cookies as crate::http::extract::FromRequestParts<()>>::from_request_parts(
        &mut parts,
        &(),
    )
    .await
    else {
        panic!("Cookies without CookieLayer must be rejected");
    };
    assert_eq!(
        crate::CallFailure::class(&missing),
        crate::FailureClass::Settled
    );
    assert!(!crate::CallFailure::may_have_executed(&missing));
}
