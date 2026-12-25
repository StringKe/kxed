use super::{MIB, boot, files};
use futures_util::StreamExt;
use http_body_util::BodyExt;
use kxed_core::http::body::Bytes;
use kxed_core::http::extract::State;
use kxed_core::http::middleware::map_request;
use kxed_core::http::{Body, BodyLimit, Request, Router, StatusCode, header, post};
use kxed_core::{AppErr, FileRule, FormPart, Multipart};
use kxed_plugins::object_store::object_store::path::Path;
use kxed_plugins::object_store::{FilePartStore, ObjectStoreClient};
use std::sync::Arc;

type Chunks = Vec<Result<Bytes, std::io::Error>>;

async fn receive(
    State(stores): State<Arc<ObjectStoreClient>>,
    mut form: Multipart,
) -> Result<String, AppErr> {
    while let Some(part) = form.next_part(&FileRule::new()).await? {
        if let FormPart::File(file) = part {
            let stored = file.store(&stores, &Path::from("uploads/report")).await?;
            return Ok(stored.size.to_string());
        }
    }
    Err(AppErr::bad_request("file is required"))
}

/// PNG 头加填充的整个 multipart 请求体，按 64 KiB 切块。
pub(super) fn whole(len: usize) -> Chunks {
    let mut body =
        b"--X\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.png\"\r\n\r\n"
            .to_vec();
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    body.extend_from_slice(png);
    body.extend((png.len()..len).map(|index| (index % 251) as u8));
    body.extend_from_slice(b"\r\n--X--\r\n");
    body.chunks(64 * 1024)
        .map(|chunk| Ok(Bytes::copy_from_slice(chunk)))
        .collect()
}

/// multer 会一次读完已就绪的块，逐块让出后错误才出现在文件中途。
pub(super) async fn send(stores: &Arc<ObjectStoreClient>, chunks: Chunks) -> (StatusCode, String) {
    let app = Router::new()
        .route("/files", post(receive))
        .layer(map_request(|mut req| async move {
            req.extensions_mut().insert(BodyLimit(usize::MAX));
            req
        }))
        .with_state(stores.clone());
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
    let response = app.call_oneshot(request).await;
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// 1 MiB 走一次 PUT，出错时还没写；9 MiB 走分片上传，出错时暂存文件已经建好，abort 要把它删掉。
#[tokio::test]
async fn an_upload_whose_body_breaks_midway_leaves_no_files() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("objects");
    let mut running = boot(&root).await;
    let stores = running.state::<ObjectStoreClient>().unwrap();
    for len in [MIB, 9 * MIB] {
        let mut broken = whole(len);
        broken.truncate(broken.len() - 1);
        broken.push(Err(std::io::Error::other("client went away")));
        let (status, body) = send(&stores, broken).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{len}: {body}");
        assert!(body.contains(r#""error":"invalid_body""#), "{len}: {body}");
        assert!(files(&root).is_empty(), "{len}: {:?}", files(&root));
    }
    running.shutdown().await.unwrap();
}
