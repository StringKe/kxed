//! `Etagged<T>`：GET 与 HEAD 的 `If-None-Match` 命中时 304 不带 body，不命中照常 200，其他方法不做判定。

use kxed::axum::http::header;
use kxed::http::Etagged;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};

#[derive(Serialize)]
struct Price {
    sku: &'static str,
    cents: u64,
}

fn price() -> Etagged<Price> {
    Etagged(Price {
        sku: "tea",
        cents: 1999,
    })
}

async fn start() -> kxed::app::Running {
    App::new()
        .config(crate::ephemeral::config())
        .routes(|router| {
            router.get("/price", || async { price() });
            router.post("/price", || async { price() });
        })
        .start()
        .await
        .expect("start")
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

struct Seen {
    status: u16,
    etag: Option<String>,
    body: String,
}

async fn send(request: reqwest::RequestBuilder, if_none_match: Option<&str>) -> Seen {
    let request = match if_none_match {
        Some(tag) => request.header(header::IF_NONE_MATCH, tag),
        None => request,
    };
    let response = request.send().await.expect("request");
    let status = response.status().as_u16();
    let etag = response
        .headers()
        .get(header::ETAG)
        .map(|value| value.to_str().unwrap().to_owned());
    let body = response.text().await.expect("body");
    Seen { status, etag, body }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn etag_hit_answers_304_without_a_body_and_a_miss_answers_200() {
    let running = start().await;
    let url = format!("http://{}/price", running.http_addr());
    let http = client();

    let first = send(http.get(&url), None).await;
    let tag = first.etag.clone().expect("Etagged writes an ETag");
    let hit = send(http.get(&url), Some(&tag)).await;
    let listed = send(http.get(&url), Some(&format!("\"stale\", {tag}"))).await;
    let miss = send(http.get(&url), Some("W/\"stale\"")).await;
    running.shutdown().await.expect("shutdown");

    assert_eq!(first.status, 200);
    assert!(tag.starts_with("W/\""), "{tag}");
    let body: Value = kxed::serde_json::from_str(&first.body).expect("JSON body");
    assert_eq!(body, json!({ "sku": "tea", "cents": 1999 }));
    for seen in [&hit, &listed] {
        assert_eq!(seen.status, 304);
        assert_eq!(seen.body, "");
        assert_eq!(seen.etag.as_deref(), Some(tag.as_str()));
    }
    assert_eq!(miss.status, 200);
    assert_eq!(miss.body, first.body);
    assert_eq!(miss.etag, first.etag);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn etag_head_follows_get_and_other_methods_are_not_revalidated() {
    let running = start().await;
    let url = format!("http://{}/price", running.http_addr());
    let http = client();

    let tag = send(http.get(&url), None).await.etag.expect("ETag");
    let head_hit = send(http.head(&url), Some(&tag)).await;
    let head_miss = send(http.head(&url), Some("W/\"stale\"")).await;
    let post = send(http.post(&url), Some(&tag)).await;
    running.shutdown().await.expect("shutdown");

    assert_eq!(head_hit.status, 304);
    assert_eq!(head_hit.etag.as_deref(), Some(tag.as_str()));
    assert_eq!(head_miss.status, 200);
    assert_eq!(head_miss.etag.as_deref(), Some(tag.as_str()));
    assert_eq!(head_miss.body, "");
    assert_eq!(post.status, 200);
    assert!(post.body.contains("\"tea\""), "{}", post.body);
}
