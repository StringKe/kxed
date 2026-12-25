//! 提取器正常/失败路径、415/413/404/405、HEAD 自动响应、尾斜杠 308 与路径百分号编码快照。

use crate::{
    EchoPayload, SearchParams, assert_json_error, no_redirect_client, raw_exchange,
    start_snapshot_app,
};
use kxed::http::TrailingSlashPolicy;
use kxed::serde_json::{Value, json};
use reqwest::header;

const TWO_MIB: usize = 2 * 1024 * 1024;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn extractors_and_rejections_match_golden_contract() {
    let running = start_snapshot_app(TrailingSlashPolicy::Strict, &[], None).await;
    let base = format!("http://{}", running.http_addr());
    let client = no_redirect_client();

    let json_ok = client
        .post(format!("{base}/api/json"))
        .json(&EchoPayload {
            name: "kxed".to_owned(),
            count: 7,
        })
        .send()
        .await
        .expect("json ok");
    assert_eq!(json_ok.status(), 200);
    assert!(
        json_ok.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("application/json")
    );
    let body: Value = json_ok.json().await.expect("echo json");
    assert_eq!(body, json!({ "name": "kxed", "count": 7 }));

    let query_ok = client
        .get(format!("{base}/api/query?page=2&tag=rust"))
        .send()
        .await
        .expect("query ok");
    assert_eq!(query_ok.status(), 200);
    let query_body: SearchParams = query_ok.json().await.expect("query body");
    assert_eq!((query_body.page, query_body.tag.as_str()), (2, "rust"));

    let form_ok = client
        .post(format!("{base}/api/form"))
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body("page=3&tag=http")
        .send()
        .await
        .expect("form ok");
    assert_eq!(form_ok.status(), 200);
    let form_body: SearchParams = form_ok.json().await.expect("form body");
    assert_eq!((form_body.page, form_body.tag.as_str()), (3, "http"));

    let path_ok = client
        .get(format!("{base}/api/items/42"))
        .send()
        .await
        .expect("path ok");
    assert_eq!(path_ok.status(), 200);
    assert_eq!(
        path_ok.headers()[header::CONTENT_TYPE],
        "text/plain; charset=utf-8"
    );
    assert_eq!(path_ok.text().await.expect("path text"), "42");

    let prefixed = client
        .get(format!("{base}/api/bot123%3Aabc/send"))
        .send()
        .await
        .expect("prefixed path");
    assert_eq!(prefixed.status(), 200);
    assert_eq!(prefixed.text().await.expect("prefixed text"), "123:abc");

    let missing_field = client
        .post(format!("{base}/api/json"))
        .json(&json!({}))
        .send()
        .await
        .expect("missing json field");
    assert_json_error(missing_field, 400, "invalid_json").await;

    let bad_syntax = client
        .post(format!("{base}/api/json"))
        .header(header::CONTENT_TYPE, "application/json")
        .body("{not-json")
        .send()
        .await
        .expect("bad json syntax");
    assert_json_error(bad_syntax, 400, "invalid_json").await;

    let bad_query = client
        .get(format!("{base}/api/query"))
        .send()
        .await
        .expect("missing query");
    assert_json_error(bad_query, 400, "invalid_query").await;

    let bad_form = client
        .post(format!("{base}/api/form"))
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body("page=abc&tag=x")
        .send()
        .await
        .expect("bad form");
    assert_json_error(bad_form, 400, "invalid_form").await;

    let bad_path = client
        .get(format!("{base}/api/items/not-a-number"))
        .send()
        .await
        .expect("bad path");
    assert_json_error(bad_path, 400, "invalid_path").await;

    let wrong_media = client
        .post(format!("{base}/api/json"))
        .header(header::CONTENT_TYPE, "text/plain")
        .body(r#"{"name":"kxed","count":1}"#)
        .send()
        .await
        .expect("wrong media type");
    assert_json_error(wrong_media, 415, "unsupported_media_type").await;

    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn body_limit_413_404_405_and_auto_head_match_golden_contract() {
    let running = start_snapshot_app(TrailingSlashPolicy::Strict, &[], None).await;
    let addr = running.http_addr();
    let base = format!("http://{addr}");
    let client = no_redirect_client();

    let mut oversized = format!(
        "POST /api/raw HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        TWO_MIB + 1
    )
    .into_bytes();
    oversized.resize(oversized.len() + TWO_MIB + 1, b'a');
    let too_large = raw_exchange(addr, &oversized).await;
    assert_eq!(too_large.status, 413);
    assert_eq!(
        too_large.headers.get("connection").map(String::as_str),
        Some("close")
    );
    assert!(
        too_large.body.contains("server.http.max_body_bytes"),
        "{:?}",
        too_large.body
    );

    let not_found = client
        .get(format!("{base}/api/does-not-exist"))
        .send()
        .await
        .expect("404");
    assert_eq!(not_found.status(), 404);
    assert_eq!(not_found.text().await.expect("404 body"), "");

    let method_not_allowed = client
        .delete(format!("{base}/api/items/1"))
        .send()
        .await
        .expect("405");
    assert_eq!(method_not_allowed.status(), 405);
    let allow = method_not_allowed
        .headers()
        .get(header::ALLOW)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert_eq!(allow, "GET,HEAD");
    assert_eq!(method_not_allowed.text().await.expect("405 body"), "");

    let head = client
        .head(format!("{base}/api/items/42"))
        .send()
        .await
        .expect("head");
    assert_eq!(head.status(), 200);
    assert_eq!(
        head.headers()[header::CONTENT_TYPE],
        "text/plain; charset=utf-8"
    );
    assert_eq!(head.headers()[header::CONTENT_LENGTH], "2");
    assert_eq!(head.text().await.expect("head body"), "");

    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn trailing_slash_308_and_percent_encoding_match_golden_contract() {
    let running = start_snapshot_app(TrailingSlashPolicy::Redirect308, &[], None).await;
    let addr = running.http_addr();
    let base = format!("http://{addr}");
    let client = no_redirect_client();

    let redirected = client
        .get(format!("{base}/api/items/42/?k=1"))
        .send()
        .await
        .expect("308");
    assert_eq!(redirected.status(), 308);
    assert_eq!(redirected.headers()[header::LOCATION], "/api/items/42?k=1");
    assert_eq!(redirected.text().await.expect("308 body"), "");

    // 用原始 TCP 保留双前导斜杠，断言绝不生成协议相对 `//evil.com` 开放重定向。
    let open_redirect = raw_exchange(
        addr,
        format!("GET //evil.com/ HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes(),
    )
    .await;
    assert_eq!(open_redirect.status, 308);
    let location = open_redirect
        .headers
        .get("location")
        .expect("location header");
    assert_eq!(location, "/evil.com");
    assert!(!location.starts_with("//"), "open redirect: {location}");

    // axum 0.8.9 对非十六进制 `%ZZ` 原样保留，对非 UTF-8 字节序列拒绝并返回 400 `invalid_path`。
    let bad_pct = raw_exchange(
        addr,
        format!("GET /api/text/%ZZ HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n")
            .as_bytes(),
    )
    .await;
    assert_eq!(bad_pct.status, 200);
    assert_eq!(bad_pct.body, "%ZZ");

    for invalid_utf8 in ["/api/text/%FF", "/api/text/%C3%28"] {
        let resp = raw_exchange(
            addr,
            format!("GET {invalid_utf8} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .await;
        assert_eq!(resp.status, 400, "{invalid_utf8}");
        assert!(
            resp.headers
                .get("content-type")
                .is_some_and(|ct| ct.starts_with("application/json")),
            "{:?}",
            resp.headers
        );
        let parsed: Value = serde_json::from_str(&resp.body).expect("json error");
        assert_eq!(parsed["error"], "invalid_path", "{parsed}");
    }

    running.shutdown().await.expect("shutdown");
}
