use super::{SERIAL, harness, required};
use futures_util::StreamExt;
use kxed_core::http::body::Bytes;
use kxed_core::http::extract::State;
use kxed_core::http::middleware::map_request;
use kxed_core::http::{Body, BodyLimit, Request, Router, StatusCode, header, post};
use kxed_core::{AppErr, FileRule, FormPart, Multipart};
use kxed_plugins::object_store::object_store::path::Path;
use kxed_plugins::object_store::{FilePartStore, ObjectStoreClient};
use std::sync::Arc;

pub(super) const KEY: &str = "kxed-test/object-store/upload.png";
pub(super) const MIB: usize = 1024 * 1024;

async fn receive(
    State(stores): State<Arc<ObjectStoreClient>>,
    mut form: Multipart,
) -> Result<String, AppErr> {
    let rule = FileRule::new().max_bytes(10 * MIB as u64);
    while let Some(part) = form.next_part(&rule).await? {
        if let FormPart::File(file) = part {
            let stored = file.store(&stores, &Path::from(KEY)).await?;
            return Ok(stored.size.to_string());
        }
    }
    Err(AppErr::bad_request("file is required"))
}

pub(super) fn form(content: &[u8]) -> Vec<u8> {
    let mut body =
        b"--X\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.png\"\r\n\r\n"
            .to_vec();
    body.extend_from_slice(content);
    body.extend_from_slice(b"\r\n--X--\r\n");
    body
}

async fn send(
    stores: &Arc<ObjectStoreClient>,
    chunks: Vec<Result<Bytes, std::io::Error>>,
) -> StatusCode {
    send_observed(stores, chunks, |_| {}).await
}

/// `on_chunk` 在第 n 块交给 handler 之前运行，用例借它在上传途中改变存储的状态。
pub(super) async fn send_observed(
    stores: &Arc<ObjectStoreClient>,
    chunks: Vec<Result<Bytes, std::io::Error>>,
    mut on_chunk: impl FnMut(usize) + Send + 'static,
) -> StatusCode {
    let app = Router::new()
        .route("/files", post(receive))
        .layer(map_request(|mut req| async move {
            req.extensions_mut().insert(BodyLimit(usize::MAX));
            req
        }))
        .with_state(stores.clone());
    // multer 会一次读完所有已就绪的块；逐块让出，错误才出现在已写出分片之后。
    let paced = futures_util::stream::iter(chunks)
        .enumerate()
        .then(move |(index, chunk)| {
            on_chunk(index);
            async move {
                tokio::task::yield_now().await;
                chunk
            }
        });
    let request = Request::builder()
        .method("POST")
        .uri("/files")
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=X")
        .body(Body::from_stream(paced))
        .unwrap();
    app.call_oneshot(request).await.status()
}

pub(super) fn streamed(bytes: &[u8]) -> Vec<Result<Bytes, std::io::Error>> {
    bytes
        .chunks(64 * 1024)
        .map(|chunk| Ok(Bytes::copy_from_slice(chunk)))
        .collect()
}

/// 真实 S3 上分片上传只有 abort 之后才不占空间；失败的那次不能留下对象。
/// 规则设了 `max_bytes`，所以走按已知大小准入的 `writer_bounded`。
#[tokio::test]
#[ignore = "needs an S3-compatible endpoint: set KXED_TEST_S3_ENDPOINT and its credentials"]
async fn uploaded_files_reach_s3_in_parts_and_a_failed_upload_leaves_no_object() {
    let _serial = SERIAL.lock().await;
    let mut running = harness(required("KXED_TEST_S3_BUCKET"))
        .boot()
        .await
        .expect("the readiness probe reaches the bucket");
    let stores = running.state::<ObjectStoreClient>().unwrap();
    let path = Path::from(KEY);
    let mut content = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    content.extend((content.len()..9 * MIB).map(|index| (index % 251) as u8));
    let whole = form(&content);

    let mut broken = streamed(&whole[..whole.len() - 1024]);
    broken.push(Err(std::io::Error::other("client went away")));
    assert_eq!(send(&stores, broken).await, StatusCode::BAD_REQUEST);
    assert!(stores.head(&path).await.unwrap_err().is_not_found());

    assert_eq!(send(&stores, streamed(&whole)).await, StatusCode::OK);
    assert_eq!(stores.head(&path).await.unwrap().size, content.len() as u64);
    let mut reader = stores.reader(&path).await.unwrap();
    let mut stored = Vec::new();
    while let Some(chunk) = reader.next_chunk().await.unwrap() {
        stored.extend_from_slice(&chunk);
    }
    assert!(
        stored == content,
        "the stored object differs from the upload"
    );
    stores.delete(&path).await.unwrap();
    running.shutdown().await.unwrap();
}
