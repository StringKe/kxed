//! `POST /_rpc/{name}` 的传输层行为：方法、内容类型、CSRF、版本头、名字查找与授权拒绝。

use crate::support::{as_bearer, as_user, body_json, boot, post};
use axum::http::StatusCode;

#[tokio::test]
async fn a_query_answers_the_value_and_rejects_anonymous_callers() {
    let mut running = boot(1, 1).await;
    let app = running.app_state();
    let anonymous = running.http().unwrap();
    let (status, _, body) = post(&anonymous, "test.whoami", &[], "null").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");

    let (status, _, body) = post(&anonymous, "test.ping", &[], "null").await;
    assert_eq!(
        status,
        StatusCode::OK,
        "a public procedure needs no identity: {body}"
    );

    let signed_in = as_user(running.http().unwrap(), app, "ann");
    let (status, _, body) = post(&signed_in, "test.whoami", &[], "null").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(serde_json::from_str::<String>(&body).unwrap(), "ann");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_mutation_echoes_its_input_and_reports_field_violations() {
    let mut running = boot(1, 1).await;
    let http = as_user(running.http().unwrap(), running.app_state(), "ann");
    let (status, _, body) = post(&http, "test.echo", &[], r#"{"text":"hello"}"#).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(serde_json::from_str::<String>(&body).unwrap(), "hello");

    let (status, _, body) = post(&http, "test.echo", &[], r#"{"text":""}"#).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let body = serde_json::from_str::<serde_json::Value>(&body).unwrap();
    assert!(body["fields"]["text"].is_array(), "{body}");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn unknown_and_internal_names_answer_the_same_bytes() {
    let mut running = boot(1, 1).await;
    let http = as_user(running.http().unwrap(), running.app_state(), "ann");
    let missing = post(&http, "test.missing", &[], "null").await;
    let internal = post(&http, "test.internal", &[], "null").await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
    assert_eq!(internal.0, missing.0);
    assert_eq!(internal.1, missing.1);
    let mut missing_body: serde_json::Value = serde_json::from_str(&missing.2).unwrap();
    let mut internal_body: serde_json::Value = serde_json::from_str(&internal.2).unwrap();
    missing_body.as_object_mut().unwrap().remove("request_id");
    internal_body.as_object_mut().unwrap().remove("request_id");
    assert_eq!(internal_body, missing_body);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_cross_site_cookie_write_is_refused() {
    let mut running = boot(1, 1).await;
    let http = as_user(running.http().unwrap(), running.app_state(), "ann");
    let refused = post(
        &http,
        "test.echo",
        &[("cookie", "sid=1"), ("sec-fetch-site", "cross-site")],
        r#"{"text":"hello"}"#,
    )
    .await;
    assert_eq!(refused.0, StatusCode::FORBIDDEN);
    assert_eq!(body_json(&refused)["error"], "rpc_cross_site_denied");

    let same_origin = post(
        &http,
        "test.echo",
        &[
            ("cookie", "sid=1"),
            ("host", "app.example.com"),
            ("origin", "http://app.example.com"),
        ],
        r#"{"text":"hello"}"#,
    )
    .await;
    assert_eq!(same_origin.0, StatusCode::OK, "{}", same_origin.2);
    running.shutdown().await.unwrap();
}

/// 跨源 SPA 用 Bearer：浏览器不会自动带它，所以不做来源判定；同样的请求换成 cookie 身份就是 403。
#[tokio::test]
async fn a_cross_site_bearer_call_passes_where_a_cookie_one_is_refused() {
    let mut running = boot(1, 1).await;
    let cross_site = [
        ("sec-fetch-site", "cross-site"),
        ("origin", "https://spa.example.com"),
    ];
    let bearer = as_bearer(running.http().unwrap(), running.app_state(), "ann");
    let allowed = post(&bearer, "test.echo", &cross_site, r#"{"text":"hello"}"#).await;
    assert_eq!(allowed.0, StatusCode::OK, "{}", allowed.2);

    let cookie = as_user(running.http().unwrap(), running.app_state(), "ann");
    let refused = post(&cookie, "test.echo", &cross_site, r#"{"text":"hello"}"#).await;
    assert_eq!(refused.0, StatusCode::FORBIDDEN);
    assert_eq!(body_json(&refused)["error"], "rpc_cross_site_denied");
    running.shutdown().await.unwrap();
}

/// 缺 `Content-Type` 的跨源 POST 不触发浏览器预检：cookie 身份必须声明 JSON，Bearer 不受影响。
#[tokio::test]
async fn a_cookie_write_without_a_content_type_is_refused() {
    let mut running = boot(1, 1).await;
    let bare = |path: &str| {
        axum::http::Request::post(path)
            .header("sec-fetch-site", "same-origin")
            .body(axum::body::Body::from(r#"{"text":"hello"}"#))
            .unwrap()
    };
    let cookie = as_user(running.http().unwrap(), running.app_state(), "ann");
    let (status, _, body) = crate::support::send(&cookie, bare("/_rpc/test.echo")).await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{body}");

    let bearer = as_bearer(running.http().unwrap(), running.app_state(), "ann");
    let (status, _, body) = crate::support::send(&bearer, bare("/_rpc/test.echo")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_client_below_the_minimum_version_is_told_to_upgrade() {
    let mut running = boot(3, 2).await;
    let http = as_user(running.http().unwrap(), running.app_state(), "ann");
    for version in ["1", "invalid"] {
        let stale = post(
            &http,
            "test.echo",
            &[("x-kxed-api", version)],
            "{invalid JSON",
        )
        .await;
        assert_eq!(stale.0, StatusCode::UPGRADE_REQUIRED);
        assert_eq!(body_json(&stale)["error"], "rpc_upgrade_required");
    }
    for headers in [[("x-kxed-api", "2")].as_slice(), &[]] {
        let current = post(&http, "test.echo", headers, r#"{"text":"hello"}"#).await;
        assert_eq!(current.0, StatusCode::OK);
    }

    for (version, expected) in [("1", StatusCode::UPGRADE_REQUIRED), ("2", StatusCode::OK)] {
        let reply = crate::support::get(&http, "/api/items/1", &[("x-kxed-api", version)]).await;
        assert_eq!(reply.0, expected, "{}", reply.2);
    }
    for (headers, status, code) in [
        (
            [("x-kxed-api", "1")].as_slice(),
            StatusCode::UPGRADE_REQUIRED,
            "rpc_upgrade_required",
        ),
        (
            [("x-kxed-api", "2")].as_slice(),
            StatusCode::NOT_FOUND,
            "not_found",
        ),
        (&[], StatusCode::NOT_FOUND, "not_found"),
    ] {
        let reply = post(&http, "test.removed", headers, "null").await;
        assert_eq!(reply.0, status, "{}", reply.2);
        assert_eq!(body_json(&reply)["error"], code);
    }
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn only_post_and_json_reach_a_procedure() {
    let mut running = boot(1, 1).await;
    let http = as_user(running.http().unwrap(), running.app_state(), "ann");
    let (status, _, _) = crate::support::get(&http, "/_rpc/test.echo", &[]).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);

    let (status, _, body) = crate::support::send(
        &http,
        axum::http::Request::post("/_rpc/test.echo")
            .header("content-type", "text/plain")
            .body(axum::body::Body::from("hello"))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{body}");
    running.shutdown().await.unwrap();
}
