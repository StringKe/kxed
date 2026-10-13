//! facade 同开 `object-store` 与 `multipart`：prelude 引入 `FilePartStore`，handler 经 `ctx.object_stores()` 把上传的文件写进对象存储。

use crate::transport_limits::transport_config;
use kxed::http::extract::{FileRule, FormPart, Multipart};
use kxed::plugins::object_store::{object_store::path::Path as ObjectPath, ObjectStorePlugin};
use kxed::prelude::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01";

async fn start() -> kxed::app::Running {
    App::new()
        .config(transport_config(&[]))
        .plugin(ObjectStorePlugin::memory())
        .routes(|router| {
            router.post(
                "/avatars/{user}",
                |ctx: AppCtx, Path(user): Path<String>, mut form: Multipart| async move {
                    let rule = FileRule::new().max_bytes(4096).mime(&["image/png"]);
                    let stores = ctx.object_stores()?;
                    while let Some(part) = form.next_part(&rule).await? {
                        if let FormPart::File(file) = part {
                            let stored = file
                                .store(&stores, &ObjectPath::from(format!("avatars/{user}")))
                                .await?;
                            return Ok(format!("{} {} {}", stored.path, stored.size, stored.mime));
                        }
                    }
                    Err(AppErr::bad_request("file is required"))
                },
            );
            router.get(
                "/avatars/{user}",
                |ctx: AppCtx, Path(user): Path<String>| async move {
                    let bytes = ctx
                        .object_stores()?
                        .get(&ObjectPath::from(format!("avatars/{user}")))
                        .await?;
                    Ok::<_, AppErr>(bytes.to_vec())
                },
            );
        })
        .start()
        .await
        .expect("start")
}

async fn upload(running: &kxed::app::Running, user: &str, content: Vec<u8>) -> (u16, String) {
    let form = reqwest::multipart::Form::new().part(
        "avatar",
        reqwest::multipart::Part::bytes(content)
            .file_name("../me.html")
            .mime_str("text/html")
            .unwrap(),
    );
    let response = reqwest::Client::new()
        .post(format!("http://{}/avatars/{user}", running.http_addr()))
        .multipart(form)
        .send()
        .await
        .expect("upload");
    let status = response.status().as_u16();
    (status, response.text().await.expect("body"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_uploaded_file_is_stored_under_the_server_key_and_reads_back() {
    let running = start().await;
    let mut content = PNG.to_vec();
    content.extend([7_u8; 1000]);
    let (status, body) = upload(&running, "42", content.clone()).await;
    assert_eq!((status, body.as_str()), (200, "avatars/42 1024 image/png"));
    let stored = reqwest::get(format!("http://{}/avatars/42", running.http_addr()))
        .await
        .expect("get")
        .bytes()
        .await
        .expect("bytes");
    assert!(stored.as_ref() == content.as_slice());

    let (status, body) = upload(&running, "43", [PNG, &[0_u8; 8192]].concat()).await;
    assert_eq!(status, 413, "{body}");
    assert!(body.contains(r#""error":"file_too_large""#), "{body}");
    let missing = reqwest::get(format!("http://{}/avatars/43", running.http_addr()))
        .await
        .expect("get");
    assert_eq!(missing.status().as_u16(), 404);
    running.shutdown().await.expect("shutdown");
}
