use super::*;

fn import(page: &[String; 3], body: &'static str) -> Request<Body> {
    Request::post("/_livecell/upload/import")
        .header("x-kxed-page", &page[0])
        .header("x-kxed-connection", &page[1])
        .header("x-kxed-csrf", &page[2])
        .header("x-kxed-revision", "0")
        .header("x-kxed-upload-field", "field%3Abody")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONTENT_LENGTH, body.len().to_string())
        .body(Body::from(body))
        .unwrap()
}

/// 票据上限是 1：转存失败时不归还票据，后一次转存就会被拒。
#[tokio::test]
async fn an_import_uses_the_upload_credentials_tickets_and_reply() {
    let uploads = Uploads::boot().await;
    uploads.runtime.set_upload_handler(
        UploadHandler::new(|_| async { Err(LiveError::internal("not an upload")) }).on_import(
            |request| async move {
                if request.url.ends_with("/private.png") {
                    return Err(LiveError::invalid("the address is not reachable"));
                }
                Ok(UploadedFile {
                    token: format!("images/{}", request.url.rsplit('/').next().unwrap()),
                    name: request.field,
                    content_type: "image/png".to_string(),
                    size: 9,
                })
            },
        ),
    );
    let page = uploads.open().await;
    let send = |page: &[String; 3], body| uploads.router.clone().oneshot(import(page, body));

    for (body, status) in [
        (
            r#"{"url":"https://img.example/private.png"}"#,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (r#"{"address":"x"}"#, StatusCode::BAD_REQUEST),
        (r#"{"url":"https://img.example/a.png"}"#, StatusCode::OK),
    ] {
        let response = send(&page, body).await.unwrap();
        assert_eq!(response.status(), status, "{body}");
        if status == StatusCode::OK {
            let bytes = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            let file: UploadedFile = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(file.token, "images/a.png");
            assert_eq!(file.name, "field:body");
        }
    }

    let mut unlisted = import(&page, r#"{"url":"https://img.example/a.png"}"#);
    unlisted
        .headers_mut()
        .insert("x-kxed-upload-field", "field%3Aother".parse().unwrap());
    let refused = uploads.router.clone().oneshot(unlisted).await.unwrap();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);

    let mut forged = page.clone();
    forged[2] = "forged".to_string();
    let refused = send(&forged, r#"{"url":"https://img.example/a.png"}"#)
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    uploads.shutdown().await;
}
