use super::*;
use axum::body::{Body, Bytes};
use axum::http::header;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01";
const JPEG: &[u8] = b"\xff\xd8\xff\xe0\0\x10JFIF\0";

struct Part<'a> {
    name: &'a str,
    file_name: Option<&'a str>,
    content_type: Option<&'a str>,
    content: &'a [u8],
}

fn file<'a>(name: &'a str, content_type: &'a str, content: &'a [u8]) -> Part<'a> {
    Part {
        name,
        file_name: Some("upload.bin"),
        content_type: Some(content_type),
        content,
    }
}

fn body(parts: &[Part<'_>]) -> Vec<u8> {
    let mut body = Vec::new();
    for part in parts {
        body.extend_from_slice(b"--X\r\n");
        let mut disposition = format!("Content-Disposition: form-data; name=\"{}\"", part.name);
        if let Some(file_name) = part.file_name {
            disposition.push_str(&format!("; filename=\"{file_name}\""));
        }
        body.extend_from_slice(disposition.as_bytes());
        body.extend_from_slice(b"\r\n");
        if let Some(content_type) = part.content_type {
            body.extend_from_slice(format!("Content-Type: {content_type}\r\n").as_bytes());
        }
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(part.content);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(b"--X--\r\n");
    body
}

async fn multipart(body: Body) -> Multipart {
    let request = Request::builder()
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=X")
        .body(body)
        .expect("request");
    Multipart::from_request(request, &())
        .await
        .expect("multipart")
}

/// 按规则读完全部 part，返回每个 part 的（字段名、判定类型、内容）或第一个错误。
async fn read_all(body: Body, rule: &FileRule) -> Result<Vec<(String, String, Bytes)>, AppErr> {
    let mut form = multipart(body).await;
    let mut files = Vec::new();
    while let Some(file) = form.next_file(rule).await? {
        let name = file.name().unwrap_or_default().to_owned();
        let mime = file.mime().to_owned();
        files.push((name, mime, file.bytes().await?));
    }
    Ok(files)
}

fn images() -> FileRule {
    FileRule::new().mime(&["image/png", "image/jpeg"])
}

#[tokio::test]
async fn multipart_next_file_judges_the_type_by_content() {
    let mut form = multipart(Body::from(body(&[file("avatar", "application/pdf", PNG)]))).await;
    let file = form
        .next_file(&images())
        .await
        .expect("png")
        .expect("one part");
    assert_eq!(file.name(), Some("avatar"));
    assert_eq!(file.file_name(), Some("upload.bin"));
    assert_eq!(file.declared_content_type(), Some("application/pdf"));
    assert_eq!(file.mime(), "image/png");
    assert_eq!(
        file.bytes().await.expect("content"),
        Bytes::from_static(PNG)
    );
    assert!(form.next_file(&images()).await.expect("end").is_none());
}

#[tokio::test]
async fn multipart_forged_content_type_is_422_validation_failed() {
    let html = b"<!DOCTYPE html><html><script>alert(1)</script></html>";
    let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>";
    let wildcard = FileRule::new().mime(&["image/*"]);
    for (content, rule) in [(&html[..], images()), (&svg[..], wildcard.clone())] {
        let parts = body(&[file("avatar", "image/png", content)]);
        let error = read_all(Body::from(parts), &rule)
            .await
            .expect_err("forged type");
        assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error.code(), Some("validation_failed"));
        assert_eq!(error.field_errors().len(), 1);
        assert_eq!(error.field_errors()[0].0, "avatar");
    }
    let jpeg = body(&[file("avatar", "image/png", JPEG)]);
    let files = read_all(Body::from(jpeg), &wildcard)
        .await
        .expect("jpeg matches image/*");
    assert_eq!(files[0].1, "image/jpeg");
}

#[tokio::test]
async fn multipart_text_fields_pass_the_type_rule_and_count_toward_max_fields() {
    let title = Part {
        name: "title",
        file_name: None,
        content_type: None,
        content: "月报".as_bytes(),
    };
    let parts = body(&[title, file("avatar", "image/png", PNG)]);
    let mut form = multipart(Body::from(parts.clone())).await;
    let rule = images().max_fields(2);
    let text = form
        .next_file(&rule)
        .await
        .expect("text field")
        .expect("part");
    assert_eq!(text.file_name(), None);
    assert_eq!(text.text().await.expect("utf-8"), "月报");
    assert!(form.next_file(&rule).await.expect("png").is_some());

    let error = read_all(Body::from(parts), &images().max_fields(1))
        .await
        .expect_err("two parts");
    assert_eq!(error.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(error.code(), Some("too_many_fields"));
    assert_eq!(error.detail("max_fields"), Some("1"));
}

#[tokio::test]
async fn multipart_part_over_max_bytes_is_413_file_too_large() {
    let large = vec![b'a'; 3 * 8192];
    for limit in [16_u64, 2 * 8192] {
        let parts = body(&[file("report", "text/csv", &large)]);
        let error = read_all(Body::from(parts), &FileRule::new().max_bytes(limit))
            .await
            .expect_err("too large");
        assert_eq!(error.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(error.code(), Some("file_too_large"));
        assert_eq!(error.detail("field"), Some("report"));
    }
    let exact = body(&[file("report", "text/csv", &large)]);
    let rule = FileRule::new()
        .max_bytes(large.len() as u64)
        .mime(&["text/plain"]);
    let files = read_all(Body::from(exact), &rule)
        .await
        .expect("exactly at the limit");
    assert_eq!(files[0].2.len(), large.len());
}

#[tokio::test]
async fn multipart_streamed_file_is_returned_whole_across_chunks() {
    let mut content = PNG.to_vec();
    content.extend((0..40_000_u32).map(|index| (index % 251) as u8));
    let parts = body(&[file("scan", "image/png", &content)]);
    let chunks: Vec<Result<Bytes, std::io::Error>> = parts
        .chunks(1000)
        .map(|chunk| Ok(Bytes::copy_from_slice(chunk)))
        .collect();
    let files = read_all(
        Body::from_stream(futures_util::stream::iter(chunks)),
        &images(),
    )
    .await
    .expect("streamed png");
    assert_eq!(files[0].1, "image/png");
    assert_eq!(&files[0].2[..], content.as_slice());
}

#[tokio::test]
async fn multipart_disconnect_mid_file_fails_the_chunk_read() {
    let mut content = PNG.to_vec();
    content.extend(vec![7_u8; 20_000]);
    let parts = body(&[file("scan", "image/png", &content)]);
    let chunks = vec![
        Ok(Bytes::copy_from_slice(&parts[..12_000])),
        Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "client went away",
        )),
    ];
    let mut form = multipart(Body::from_stream(futures_util::stream::iter(chunks))).await;
    let outcome = async {
        let mut file = form.next_file(&images()).await?.expect("part");
        while file.chunk().await?.is_some() {}
        Ok::<_, AppErr>(())
    }
    .await;
    let error = outcome.expect_err("disconnect");
    assert_eq!(error.status(), StatusCode::BAD_REQUEST);
    assert_eq!(error.code(), Some("invalid_body"));
}

#[test]
fn multipart_unrecognized_content_is_text_or_octet_stream() {
    assert_eq!(file::detect(b"name,age\nada,36\n"), "text/plain");
    assert_eq!(file::detect("价格\n".as_bytes()), "text/plain");
    assert_eq!(file::detect(&"价".as_bytes()[..2]), "text/plain");
    assert_eq!(file::detect(b"a\0b"), "application/octet-stream");
    assert_eq!(file::detect(b"\x80abc"), "application/octet-stream");
    assert_eq!(file::detect(b""), "application/octet-stream");
}
