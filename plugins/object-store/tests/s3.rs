//! 真实 S3 兼容存储上的 `ObjectStorePlugin`：readiness 探测、读写删除、存在判断、翻页列举、复制与改名、附件下载与 Range、分段读写与签名 URL。
//! 需要 `KXED_TEST_S3_ENDPOINT`、`KXED_TEST_S3_BUCKET`、`KXED_TEST_S3_ACCESS_KEY_ID` 与
//! `KXED_TEST_S3_SECRET_ACCESS_KEY`，bucket 须已存在；缺任何一个直接失败。

use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use kxed_core::testing::PluginHarness;
use kxed_plugin_object_store::object_store::signer::{Method, Url};
use kxed_plugin_object_store::{
    ObjectPath as Path, ObjectStoreClient, ObjectStorePlugin, MAX_LIST_PAGE,
};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn required(name: &str) -> String {
    std::env::var(name)
        .unwrap_or_else(|_| panic!("{name} must be set for the S3 object store round"))
}

fn harness(bucket: String) -> PluginHarness {
    let endpoint = required("KXED_TEST_S3_ENDPOINT");
    PluginHarness::new()
        .config_override("object_store.s3.endpoint", endpoint.as_str())
        .config_override("object_store.s3.bucket", bucket)
        .config_override(
            "object_store.s3.access_key_id",
            required("KXED_TEST_S3_ACCESS_KEY_ID"),
        )
        .config_override(
            "object_store.s3.secret_access_key",
            required("KXED_TEST_S3_SECRET_ACCESS_KEY"),
        )
        .config_override(
            "object_store.s3.allow_http",
            endpoint.starts_with("http://"),
        )
        .plugin(ObjectStorePlugin::new())
}

/// 不带凭据的普通 HTTP GET，证明签名 URL 本身就是授权；本轮的 RustFS 端点是明文 HTTP。
async fn fetch(url: &Url) -> (u16, Vec<u8>) {
    assert_eq!(
        url.scheme(),
        "http",
        "the S3 round uses a plain-HTTP endpoint"
    );
    let host = url.host_str().unwrap();
    let authority = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    };
    let target = format!("{}?{}", url.path(), url.query().unwrap_or_default());
    let address = (host, url.port_or_known_default().unwrap());
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    let request =
        format!("GET {target} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.unwrap();
    let head = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("an HTTP response head");
    let status = std::str::from_utf8(&response[9..12])
        .unwrap()
        .parse()
        .unwrap();
    (status, response[head + 4..].to_vec())
}

#[tokio::test]
#[ignore = "needs an S3-compatible endpoint: set KXED_TEST_S3_ENDPOINT and its credentials"]
async fn the_plugin_probes_the_bucket_and_round_trips_objects() {
    let mut running = harness(required("KXED_TEST_S3_BUCKET"))
        .boot()
        .await
        .expect("the readiness probe reaches the bucket");
    assert!(running.readiness().is_ready());
    let stores = running.state::<ObjectStoreClient>().unwrap();
    assert!(stores.signer().is_some());
    let path = Path::from("kxed-test/object-store/round-trip.txt");
    stores.put(&path, "kxed").await.unwrap();
    assert_eq!(stores.get(&path).await.unwrap().as_ref(), b"kxed");
    assert!(stores.exists(&path).await.unwrap());
    let prefix = Path::from("kxed-test/object-store");
    let listed = stores
        .list(Some(&prefix), None, MAX_LIST_PAGE)
        .await
        .unwrap();
    assert!(
        listed.objects.iter().any(|meta| meta.location == path),
        "{listed:?}"
    );
    let response = stores
        .download(&path, "round-trip.txt", &HeaderMap::new())
        .await
        .unwrap();
    assert_eq!(response.headers()["content-length"], "4");
    let body = http_body_util::BodyExt::collect(response.into_body())
        .await
        .unwrap()
        .to_bytes();
    assert_eq!(body.as_ref(), b"kxed");
    stores.delete(&path).await.unwrap();
    assert!(stores.get(&path).await.unwrap_err().is_not_found());
    assert!(!stores.exists(&path).await.unwrap());
    running.shutdown().await.unwrap();

    let wrong = harness("kxed-test-bucket-that-does-not-exist".to_owned())
        .boot()
        .await;
    assert!(wrong.is_err(), "a missing bucket fails the readiness probe");
}

#[tokio::test]
#[ignore = "needs an S3-compatible endpoint: set KXED_TEST_S3_ENDPOINT and its credentials"]
async fn multipart_writes_ranged_reads_and_signed_urls_work_against_s3() {
    let mut running = harness(required("KXED_TEST_S3_BUCKET"))
        .boot()
        .await
        .expect("the readiness probe reaches the bucket");
    let stores = running.state::<ObjectStoreClient>().unwrap();
    let path = Path::from("kxed-test/object-store/multipart.txt");
    let mut writer = stores.writer(&path).await.unwrap();
    for part in ["alpha-", "beta-", "gamma"] {
        writer.write(part.into()).await.unwrap();
    }
    writer.finish().await.unwrap();

    let mut reader = stores.reader(&path).await.unwrap().with_chunk_size(4);
    let mut content = Vec::new();
    while let Some(chunk) = reader.next_chunk().await.unwrap() {
        content.extend_from_slice(&chunk);
    }
    assert_eq!(content, b"alpha-beta-gamma");
    assert_eq!(
        stores.get_range(&path, 6..10).await.unwrap().as_ref(),
        b"beta"
    );

    let url = stores
        .signed_url(Method::GET, &path, Duration::from_secs(300))
        .await
        .unwrap();
    let (status, body) = fetch(&url).await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let expected: &[u8] = b"alpha-beta-gamma";
    assert!(body
        .windows(expected.len())
        .any(|window| window == expected));
    let mut unsigned = url.clone();
    unsigned.set_query(None);
    let (status, _) = fetch(&unsigned).await;
    assert!(
        (400..500).contains(&status),
        "an unsigned GET on the private bucket answered {status}"
    );

    stores.delete(&path).await.unwrap();
    running.shutdown().await.unwrap();
}

/// 与 `tests/integration/paging.rs`、`download.rs` 的内存与本机目录用例同一结论：S3 按 key 序翻页，复制、改名与单段 Range。
#[tokio::test]
#[ignore = "needs an S3-compatible endpoint: set KXED_TEST_S3_ENDPOINT and its credentials"]
async fn pages_copies_renames_and_ranges_agree_with_the_local_backends() {
    let mut running = harness(required("KXED_TEST_S3_BUCKET"))
        .boot()
        .await
        .expect("the readiness probe reaches the bucket");
    let stores = running.state::<ObjectStoreClient>().unwrap();
    let prefix = Path::from("kxed-test/object-store/paging");
    let stale = stores
        .list(Some(&prefix), None, MAX_LIST_PAGE)
        .await
        .unwrap();
    for meta in stale.objects {
        stores.delete(&meta.location).await.unwrap();
    }
    let keys: Vec<String> = (0..5)
        .map(|index| format!("kxed-test/object-store/paging/r{index}.csv"))
        .collect();
    for key in keys.iter().rev() {
        stores
            .put(&Path::from(key.as_str()), "0123456789")
            .await
            .unwrap();
    }
    let mut seen = Vec::new();
    let mut after: Option<Path> = None;
    loop {
        let page = stores.list(Some(&prefix), after.as_ref(), 2).await.unwrap();
        assert!(page.objects.len() <= 2, "{page:?}");
        seen.extend(page.objects.iter().map(|meta| meta.location.to_string()));
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    assert_eq!(seen, keys);

    let first = Path::from(keys[0].as_str());
    let copied = Path::from("kxed-test/object-store/paging/copied.csv");
    let moved = Path::from("kxed-test/object-store/paging/moved.csv");
    stores.copy(&first, &copied).await.unwrap();
    stores.rename(&copied, &moved).await.unwrap();
    assert!(!stores.exists(&copied).await.unwrap());
    assert_eq!(stores.get(&moved).await.unwrap().as_ref(), b"0123456789");
    let absent = Path::from("kxed-test/object-store/paging/absent.csv");
    assert!(stores
        .copy(&absent, &copied)
        .await
        .unwrap_err()
        .is_not_found());

    let mut request = HeaderMap::new();
    request.insert(header::RANGE, HeaderValue::from_static("bytes=2-5"));
    let part = stores
        .download(&moved, "moved.csv", &request)
        .await
        .unwrap();
    assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.headers()["content-range"], "bytes 2-5/10");
    let body = http_body_util::BodyExt::collect(part.into_body())
        .await
        .unwrap()
        .to_bytes();
    assert_eq!(body.as_ref(), b"2345");
    request.insert(header::RANGE, HeaderValue::from_static("bytes=10-"));
    let refused = stores
        .download(&moved, "moved.csv", &request)
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::RANGE_NOT_SATISFIABLE);

    for key in &keys {
        stores.delete(&Path::from(key.as_str())).await.unwrap();
    }
    stores.delete(&moved).await.unwrap();
    running.shutdown().await.unwrap();
}

#[cfg(feature = "multipart")]
mod upload {
    use super::{harness, required};
    use axum::body::{Body, Bytes};
    use axum::extract::{DefaultBodyLimit, State};
    use axum::http::{header, Request, StatusCode};
    use axum::routing::post;
    use axum::Router;
    use futures_util::StreamExt;
    use kxed_core::{AppErr, FileRule, FormPart, Multipart};
    use kxed_plugin_object_store::object_store::path::Path;
    use kxed_plugin_object_store::{FilePartStore, ObjectStoreClient};
    use std::sync::Arc;
    use tower::ServiceExt;

    const KEY: &str = "kxed-test/object-store/upload.png";
    const MIB: usize = 1024 * 1024;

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

    fn form(content: &[u8]) -> Vec<u8> {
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
        let app = Router::new()
            .route("/files", post(receive))
            .layer(DefaultBodyLimit::disable())
            .with_state(stores.clone());
        // multer 会一次读完所有已就绪的块；逐块让出，错误才出现在已写出分片之后。
        let paced = futures_util::stream::iter(chunks).then(|chunk| async move {
            tokio::task::yield_now().await;
            chunk
        });
        let request = Request::builder()
            .method("POST")
            .uri("/files")
            .header(header::CONTENT_TYPE, "multipart/form-data; boundary=X")
            .body(Body::from_stream(paced))
            .unwrap();
        app.oneshot(request).await.unwrap().status()
    }

    fn streamed(bytes: &[u8]) -> Vec<Result<Bytes, std::io::Error>> {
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
}
