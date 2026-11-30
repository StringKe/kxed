use super::{boot_cache, send};
use crate::cache::{response_cache, ResponseCacheConfig};
use axum::http::header::{
    ACCEPT_LANGUAGE, AUTHORIZATION, CACHE_CONTROL, COOKIE, HOST, SET_COOKIE, VARY,
};
use axum::http::{Method, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn stateful_requests_with_authorization_or_unlisted_cookies_bypass_cache() {
    let (mut running, cache) = boot_cache().await;
    let hits = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&hits);
    let config =
        ResponseCacheConfig::new(Duration::from_secs(60)).ignore_cookies(["kxed_locale", "theme"]);
    let app = Router::new()
        .route(
            "/home",
            get(move || {
                let count = Arc::clone(&count);
                async move { format!("render-{}", count.fetch_add(1, Ordering::SeqCst) + 1) }
            }),
        )
        .layer(response_cache(cache, config));

    let (_, headers, _) = send(
        &app,
        Method::GET,
        "/home",
        &[
            (HOST.as_str(), "site.test"),
            (AUTHORIZATION.as_str(), "Bearer token"),
        ],
    )
    .await;
    assert_eq!(headers["x-cache"], "BYPASS");

    let (_, headers, _) = send(
        &app,
        Method::GET,
        "/home",
        &[
            (HOST.as_str(), "site.test"),
            (COOKIE.as_str(), "session=secret"),
        ],
    )
    .await;
    assert_eq!(headers["x-cache"], "BYPASS");

    let (_, headers, _) = send(
        &app,
        Method::GET,
        "/home",
        &[
            (HOST.as_str(), "site.test"),
            (COOKIE.as_str(), "kxed_locale=en; session=secret"),
        ],
    )
    .await;
    assert_eq!(headers["x-cache"], "BYPASS");
    assert_eq!(hits.load(Ordering::SeqCst), 3);

    let (_, first_headers, first_body) = send(
        &app,
        Method::GET,
        "/home",
        &[
            (HOST.as_str(), "site.test"),
            (COOKIE.as_str(), "kxed_locale=en; theme=dark"),
        ],
    )
    .await;
    assert_eq!(first_headers["x-cache"], "MISS");

    let (_, second_headers, second_body) = send(
        &app,
        Method::GET,
        "/home",
        &[
            (HOST.as_str(), "site.test"),
            (COOKIE.as_str(), "theme=light"),
        ],
    )
    .await;
    assert_eq!(second_headers["x-cache"], "HIT");
    assert_eq!(first_body, second_body);
    assert_eq!(hits.load(Ordering::SeqCst), 4);
    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn private_and_oversized_responses_are_never_stored_in_cache() {
    let (mut running, cache) = boot_cache().await;
    let hits = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&hits);
    let config = ResponseCacheConfig::new(Duration::from_secs(60)).max_body_bytes(64);
    let app = Router::new()
        .route(
            "/case/{kind}",
            get(
                move |axum::extract::Path(kind): axum::extract::Path<String>| {
                    let count = Arc::clone(&count);
                    async move {
                        let n = count.fetch_add(1, Ordering::SeqCst) + 1;
                        match kind.as_str() {
                            "cookie" => ([(SET_COOKIE, "a=1")], format!("c-{n}")).into_response(),
                            "private" => {
                                ([(CACHE_CONTROL, "private, max-age=60")], format!("p-{n}"))
                                    .into_response()
                            }
                            "nostore" => {
                                ([(CACHE_CONTROL, "no-store")], format!("ns-{n}")).into_response()
                            }
                            "nocache" => {
                                ([(CACHE_CONTROL, "no-cache")], format!("nc-{n}")).into_response()
                            }
                            "varystar" => ([(VARY, "*")], format!("vs-{n}")).into_response(),
                            "big" => "x".repeat(128).into_response(),
                            _ => (StatusCode::NOT_FOUND, "missing").into_response(),
                        }
                    }
                },
            ),
        )
        .layer(response_cache(cache, config));

    for path in [
        "/case/cookie",
        "/case/private",
        "/case/nostore",
        "/case/nocache",
        "/case/varystar",
        "/case/big",
        "/case/missing",
    ] {
        let before = hits.load(Ordering::SeqCst);
        let (_, first, body1) =
            send(&app, Method::GET, path, &[(HOST.as_str(), "site.test")]).await;
        let (_, second, body2) =
            send(&app, Method::GET, path, &[(HOST.as_str(), "site.test")]).await;
        assert_eq!(first["x-cache"], "BYPASS", "{path}");
        assert_eq!(second["x-cache"], "BYPASS", "{path}");
        assert_eq!(hits.load(Ordering::SeqCst), before + 2, "{path}");
        if path == "/case/big" {
            assert_eq!(body1.len(), 128);
            assert_eq!(body2.len(), 128);
        }
    }
    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn unknown_query_parameters_bypass_while_allowed_and_ignored_prevent_poisoning() {
    let (mut running, cache) = boot_cache().await;
    let hits = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&hits);
    let config = ResponseCacheConfig::new(Duration::from_secs(60))
        .allow_query_params(["page", "sort"])
        .ignore_query_params(["utm_source"]);
    let app = Router::new()
        .route(
            "/list",
            get(move || {
                let count = Arc::clone(&count);
                async move { format!("list-{}", count.fetch_add(1, Ordering::SeqCst) + 1) }
            }),
        )
        .layer(response_cache(cache, config));

    let (_, headers, _) = send(
        &app,
        Method::GET,
        "/list?evil=1",
        &[(HOST.as_str(), "site.test")],
    )
    .await;
    assert_eq!(headers["x-cache"], "BYPASS");

    let (_, first, body1) = send(
        &app,
        Method::GET,
        "/list?page=1&sort=asc&utm_source=ads",
        &[
            (HOST.as_str(), "site.test"),
            (ACCEPT_LANGUAGE.as_str(), "en"),
        ],
    )
    .await;
    assert_eq!(first["x-cache"], "MISS");

    let (_, second, body2) = send(
        &app,
        Method::GET,
        "/list?sort=asc&page=1&utm_source=newsletter",
        &[
            (HOST.as_str(), "SITE.TEST."),
            ("x-forwarded-host", "evil.attacker"),
            (ACCEPT_LANGUAGE.as_str(), "en"),
        ],
    )
    .await;
    assert_eq!(second["x-cache"], "HIT");
    assert_eq!(body1, body2);

    let (_, diff_lang, body3) = send(
        &app,
        Method::GET,
        "/list?page=1&sort=asc",
        &[
            (HOST.as_str(), "site.test"),
            (ACCEPT_LANGUAGE.as_str(), "zh-CN"),
        ],
    )
    .await;
    assert_eq!(diff_lang["x-cache"], "MISS");
    assert_ne!(body3, body1);
    running.shutdown().await.expect("shutdown");
}
