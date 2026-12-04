//! `app.key` 经真实 HTTP pipeline 生效：`Cookies` 写入变成 `Set-Cookie`、带回后能解开，签名 URL 过 `require_signature()`，未配置 `app.key` 时签发入口 fail-closed。

use crate::transport_limits::{http_get, split_response, transport_config};
use kxed::app::Running;
use kxed::http::get;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};

/// 固定高熵 64 字节测试主密钥的标准 base64。
fn test_key() -> Value {
    json!(
        "ASdJc5G/2QMhR3mTse8JI0FnidPxHzlDYYfZ8xEvSWOB58kzEX9Zg+HHORNxr4njwScJU7Gf+cMhB1mzke/JIw=="
    )
}

async fn link(ctx: AppCtx) -> Result<String, AppErr> {
    Ok(ctx.signer()?.sign_url("/guarded?u=7", None)?)
}

async fn put_cart(cookies: Cookies) -> Result<&'static str, AppErr> {
    cookies.add_private(Cookie::new("cart", "sku-7"))?;
    cookies.add_signed(Cookie::new("seen", "yes"))?;
    Ok("ok")
}

async fn read_cart(cookies: Cookies) -> String {
    let cart = cookies
        .get_private("cart")
        .map(|cookie| cookie.value().to_owned());
    let seen = cookies
        .get_signed("seen")
        .map(|cookie| cookie.value().to_owned());
    format!("{}|{}", cart.unwrap_or_default(), seen.unwrap_or_default())
}

async fn start(overrides: &[(&str, Value)]) -> Running {
    App::new()
        .config(transport_config(overrides))
        .routes(|router| {
            router
                .route(
                    "/guarded",
                    get(|| async { "guarded" }).layer(require_signature()),
                )
                .route("/link", get(link))
                .route("/cart", get(put_cart))
                .route("/cart/read", get(read_cart));
        })
        .start()
        .await
        .expect("start")
}

fn set_cookies(response: &str) -> Vec<String> {
    response
        .lines()
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("set-cookie")
                .then(|| value.trim().to_owned())
        })
        .collect()
}

fn cookie_header(set_cookies: &[String]) -> String {
    let pairs = set_cookies
        .iter()
        .map(|line| line.split(';').next().unwrap_or_default())
        .collect::<Vec<_>>();
    format!("Cookie: {}\r\n", pairs.join("; "))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn private_and_signed_cookies_round_trip_through_the_pipeline() {
    let running = start(&[("app.key", test_key())]).await;
    let written = http_get(running.http, "/cart", "").await;
    let cookies = set_cookies(&written);
    let header = cookie_header(&cookies);
    let read = http_get(running.http, "/cart/read", &header).await;
    let tampered = header.replace("seen=", "seen=x");
    let rejected = http_get(running.http, "/cart/read", &tampered).await;
    running.shutdown().await.expect("shutdown");

    assert_eq!(split_response(&written).0, 200, "{written}");
    assert_eq!(cookies.len(), 2, "{written}");
    assert!(
        cookies.iter().all(|line| line.contains("HttpOnly")
            && line.contains("SameSite=Lax")
            && line.contains("Path=/")),
        "{cookies:?}"
    );
    assert!(
        !cookies.iter().any(|line| line.contains("sku-7")),
        "the private value is not readable: {cookies:?}"
    );
    assert_eq!(split_response(&read).1, "sku-7|yes", "{read}");
    assert_eq!(split_response(&rejected).1, "sku-7|", "{rejected}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_signed_url_passes_require_signature_and_a_bare_one_is_403() {
    let running = start(&[("app.key", test_key())]).await;
    let link = http_get(running.http, "/link", "").await;
    let signed = split_response(&link).1.to_owned();
    let accepted = http_get(running.http, &signed, "").await;
    let tampered = http_get(running.http, &signed.replace("u=7", "u=8"), "").await;
    let bare = http_get(running.http, "/guarded?u=7", "").await;
    running.shutdown().await.expect("shutdown");

    assert!(signed.starts_with("/guarded?"), "{link}");
    assert_eq!(split_response(&accepted), (200, "guarded"), "{accepted}");
    for response in [&tampered, &bare] {
        assert_eq!(split_response(response).0, 403, "{response}");
        assert!(response.contains("signature_invalid"), "{response}");
    }
}

/// 同一把过短的 `app.key`，`config check` 预检与 `start` 给出同一结论，错误不回显输入。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_short_app_key_fails_the_preflight_and_start_alike() {
    let short = "dG9vLXNob3J0LXNlY3JldA==";
    let overrides = [("app.key", json!(short))];
    let report = App::new()
        .config(transport_config(&overrides))
        .check_config();
    let started = App::new()
        .config(transport_config(&overrides))
        .start()
        .await
        .err()
        .expect("a short app.key must not start");

    assert!(!report.is_ok(), "{report}");
    for text in [report.to_string(), started.to_string()] {
        assert!(
            text.contains("app") && text.contains("at least 64 bytes"),
            "{text}"
        );
        assert!(!text.contains(short), "{text}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_app_key_signing_and_private_cookies_fail_closed() {
    let running = start(&[]).await;
    let link = http_get(running.http, "/link", "").await;
    let cart = http_get(running.http, "/cart", "").await;
    running.shutdown().await.expect("shutdown");

    for response in [&link, &cart] {
        assert_eq!(split_response(response).0, 500, "{response}");
        assert!(response.contains("app_key_missing"), "{response}");
        assert!(set_cookies(response).is_empty(), "{response}");
    }
}
