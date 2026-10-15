//! 进程级读缓冲额度：读进内存的当前段与预取段都占额度，额度不够时不预取、退回逐段读取，`download` 连首段都拿不到时回 503。

use axum::http::{HeaderMap, StatusCode};
use http_body_util::BodyExt;
use kxed_core::{AppErr, CallFailure};
use kxed_plugin_object_store::object_store::path::Path;
use kxed_plugin_object_store::{ObjectStoreError, ObjectStores};

const KIB: usize = 1024;

fn content(len: usize) -> Vec<u8> {
    (0..len).map(|index| (index % 251) as u8).collect()
}

/// 首段占满额度的下载还在进行时，第二个下载在发响应头之前得到 `Busy`，转成 503 `object_store_busy`；前一个结束后照常下发。
#[tokio::test]
async fn a_download_without_budget_for_its_first_chunk_is_refused_before_any_header() {
    let stores = ObjectStores::memory().with_read_buffer_bytes(64 * KIB as u64);
    let path = Path::from("exports/video.mp4");
    let body = content(200 * KIB);
    stores.put(&path, body.clone()).await.unwrap();
    let request = HeaderMap::new();
    let first = stores.download(&path, "video.mp4", &request).await.unwrap();
    let refused = stores.download(&path, "video.mp4", &request).await;
    let error = refused.expect_err("the first download holds the whole budget");
    assert!(matches!(error, ObjectStoreError::Busy), "{error:?}");
    assert_eq!(CallFailure::code(&error), "object_store_busy");
    let response = AppErr::from(error);
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.code(), Some("object_store_busy"));
    drop(first);
    let again = stores.inline(&path, "video/mp4", &request).await.unwrap();
    assert_eq!(again.status(), StatusCode::OK);
    let received = again.into_body().collect().await.unwrap().to_bytes();
    assert!(
        received.as_ref() == body.as_slice(),
        "the body is not the object"
    );
}

/// 额度只够一段时不预取：逐段读出的内容仍是整个对象。
#[tokio::test]
async fn a_budget_for_one_chunk_still_reads_the_whole_object() {
    let stores = ObjectStores::memory().with_read_buffer_bytes(100 * KIB as u64);
    let path = Path::from("exports/report.csv");
    let body = content(1024 * KIB);
    stores.put(&path, body.clone()).await.unwrap();
    let reader = stores.reader(&path).await.unwrap();
    let mut reader = reader.with_chunk_size(64 * KIB as u64);
    let mut joined = Vec::new();
    while let Some(chunk) = reader.next_chunk().await.unwrap() {
        assert!(chunk.len() <= 64 * KIB, "{}", chunk.len());
        joined.extend_from_slice(&chunk);
    }
    assert!(joined == body, "the chunks do not add up to the object");
}

/// 交出一段后，这一段与预取的下一段一起占着额度；读者被丢弃时两段的额度都归还。
#[tokio::test]
async fn the_chunk_handed_out_and_the_prefetched_one_both_hold_budget() {
    let stores = ObjectStores::memory().with_read_buffer_bytes(128 * KIB as u64);
    let (large, small) = (Path::from("exports/large.bin"), Path::from("exports/a.txt"));
    stores.put(&large, content(1024 * KIB)).await.unwrap();
    stores.put(&small, "a").await.unwrap();
    let request = HeaderMap::new();
    let reader = stores.reader(&large).await.unwrap();
    let mut reader = reader.with_chunk_size(64 * KIB as u64);
    assert_eq!(reader.next_chunk().await.unwrap().unwrap().len(), 64 * KIB);
    let refused = stores.download(&small, "a.txt", &request).await;
    assert!(
        matches!(refused, Err(ObjectStoreError::Busy)),
        "{refused:?}"
    );
    drop(reader);
    let served = stores.download(&small, "a.txt", &request).await.unwrap();
    let received = served.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(received.as_ref(), b"a");
}
