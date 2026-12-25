//! `GET /_rpc/_describe` 与 `./app rpc list`：对外描述要求登录、不含授权值，int64 字段有计数。

use crate::support::{as_user, boot, get};
use kxed_core::http::StatusCode;
use kxed_runtime::procedure::document::{describe, wide_integers};
use kxed_runtime::procedure::procedures;

#[tokio::test]
async fn describe_requires_signing_in_and_lists_public_names_only() {
    let mut running = boot(4, 1).await;
    let anonymous = running.http().unwrap();
    let (status, _, body) = get(&anonymous, "/_rpc/_describe", &[]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");

    let http = as_user(running.http().unwrap(), running.app_state(), "ann");
    let (status, _, body) = get(&http, "/_rpc/_describe", &[]).await;
    assert_eq!(status, StatusCode::OK);
    let document: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(document["api_version"], 4);
    let names: Vec<&str> = document["procedures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"test.echo"));
    assert!(names.contains(&"upload.begin"));
    assert!(names.contains(&"session.current"));
    assert!(!names.contains(&"test.internal"));
    for entry in document["procedures"].as_array().unwrap() {
        assert!(entry.get("access").is_none());
        assert!(entry.get("layers").is_none());
        assert!(entry["input"]["root"].is_object(), "{entry}");
    }
    running.shutdown().await.unwrap();
}

#[test]
fn the_document_is_sorted_and_reads_the_same_both_ways() {
    let document = describe(2, None);
    let names: Vec<&str> = document["procedures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted);
}

fn wide(name: &str) -> Vec<String> {
    let descriptor = procedures()
        .map(|registration| registration.descriptor)
        .find(|descriptor| descriptor.name == name)
        .expect("the test procedure is registered");
    wide_integers(descriptor)
}

/// `test.fetch` 的 `id` 是 u64：schema 里是 `integer` 加 `int64` 且没有上界，属于 JS 丢精度的字段；返回值本身也是 u64。
#[test]
fn an_int64_field_without_a_maximum_is_reported_with_its_path() {
    assert_eq!(wide("test.fetch"), ["input.id", "output"]);
}

/// 响应里的 u64 与请求里的一样丢精度，只有 output 带它的 procedure 也要被报出。
#[test]
fn an_int64_in_the_output_alone_is_reported() {
    assert_eq!(wide("test.receipt"), ["output.id"]);
    assert!(wide("test.echo").is_empty());
}
