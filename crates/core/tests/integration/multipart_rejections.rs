use kxed_core::http::body::{Body, Bytes};
use kxed_core::http::extract::{FromRequest, Request};
use kxed_core::http::{StatusCode, header};
use kxed_core::{AppErr, Multipart};

const HEAD: &str = "--X\r\nContent-Disposition: form-data; name=\"file\"\r\n\r\npartial";

async fn read_all(chunks: Vec<Result<Bytes, std::io::Error>>) -> AppErr {
    let request = Request::builder()
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=X")
        .body(Body::from_stream(futures_util::stream::iter(chunks)))
        .expect("request");
    let outcome: Result<(), AppErr> = async {
        let mut multipart = Multipart::from_request(request, &()).await?;
        while let Some(field) = multipart.next_field().await? {
            field.bytes().await?;
        }
        Ok(())
    }
    .await;
    outcome.expect_err("an incomplete multipart body must be rejected")
}

#[tokio::test]
async fn a_body_read_failure_mid_upload_is_400_invalid_body() {
    let error = read_all(vec![
        Ok(Bytes::from_static(HEAD.as_bytes())),
        Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "client went away",
        )),
    ])
    .await;
    assert_eq!(error.status(), StatusCode::BAD_REQUEST);
    assert_eq!(error.code(), Some("invalid_body"));
}

#[tokio::test]
async fn a_body_ending_without_the_closing_boundary_is_400_invalid_multipart() {
    let error = read_all(vec![Ok(Bytes::from_static(HEAD.as_bytes()))]).await;
    assert_eq!(error.status(), StatusCode::BAD_REQUEST);
    assert_eq!(error.code(), Some("invalid_multipart"));
}
