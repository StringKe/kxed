use super::*;
use crate::http::body::{Body, Bytes};
use crate::http::header;

mod field;

pub(super) const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01";
const JPEG: &[u8] = b"\xff\xd8\xff\xe0\0\x10JFIF\0";

pub(super) struct Part<'a> {
    name: &'a str,
    file_name: Option<&'a str>,
    content_type: Option<&'a str>,
    content: &'a [u8],
}

pub(super) fn file<'a>(name: &'a str, content_type: &'a str, content: &'a [u8]) -> Part<'a> {
    Part {
        name,
        file_name: Some("upload.bin"),
        content_type: Some(content_type),
        content,
    }
}

pub(super) fn body(parts: &[Part<'_>]) -> Vec<u8> {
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

/// 读完全部 part 的结果：文件是（字段名、判定类型、内容），文本字段是（字段名、`text`、值）。
pub(super) type Read = (String, String, Bytes);

/// 按规则读完全部 part，返回每个 part 或第一个错误。
pub(super) async fn read_all(body: Body, rule: &FileRule) -> Result<Vec<Read>, AppErr> {
    let mut form = multipart(body).await;
    let mut parts = Vec::new();
    while let Some(part) = form.next_part(rule).await? {
        parts.push(match part {
            FormPart::Text { name, value } => (name, "text".to_owned(), Bytes::from(value)),
            FormPart::File(file) => {
                let name = file.name().to_owned();
                let mime = file.mime().to_owned();
                (name, mime, file.bytes().await?)
            }
        });
    }
    Ok(parts)
}

fn images() -> FileRule {
    FileRule::new().mime(&["image/png", "image/jpeg"])
}

pub(super) fn text<'a>(name: &'a str, content: &'a [u8]) -> Part<'a> {
    Part {
        name,
        file_name: None,
        content_type: None,
        content,
    }
}

#[tokio::test]
async fn multipart_next_part_judges_the_file_type_by_content() {
    let mut form = multipart(Body::from(body(&[file("avatar", "application/pdf", PNG)]))).await;
    let Some(FormPart::File(file)) = form.next_part(&images()).await.expect("png") else {
        panic!("one file part");
    };
    assert_eq!(file.name(), "avatar");
    assert_eq!(file.file_name(), "upload.bin");
    assert_eq!(file.declared_content_type(), Some("application/pdf"));
    assert_eq!(file.mime(), "image/png");
    assert_eq!(
        file.bytes().await.expect("content"),
        Bytes::from_static(PNG)
    );
    assert!(form.next_part(&images()).await.expect("end").is_none());
}

#[tokio::test]
async fn multipart_forged_content_type_is_422_with_a_file_type_violation() {
    let html = b"<!DOCTYPE html><html><script>alert(1)</script></html>";
    let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>";
    let declared = b"<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>";
    let wildcard = FileRule::new().mime(&["image/*"]);
    for (content, rule) in [
        (&html[..], images()),
        (&svg[..], wildcard.clone()),
        (&declared[..], wildcard.clone()),
    ] {
        let parts = body(&[file("avatar", "image/png", content)]);
        let error = read_all(Body::from(parts), &rule)
            .await
            .expect_err("forged type");
        assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error.code(), Some("validation_failed"));
        assert_eq!(error.field_errors().len(), 1);
        assert_eq!(error.field_errors()[0].0, "avatar");
        let violation = &error.violations()[0];
        assert_eq!(violation.rule(), "file_type");
        assert_eq!(violation.param("mime"), Some(file::detect_mime(content)));
    }
    let jpeg = body(&[file("avatar", "image/png", JPEG)]);
    let files = read_all(Body::from(jpeg), &wildcard)
        .await
        .expect("jpeg matches image/*");
    assert_eq!(files[0].1, "image/jpeg");
}

#[tokio::test]
async fn multipart_type_rejection_has_the_valid_response_shape() {
    let parts = body(&[file("avatar", "image/png", b"plain text")]);
    let error = read_all(Body::from(parts), &images())
        .await
        .expect_err("text is not an image");
    let response = crate::http::response::IntoResponse::into_response(error);
    let bytes = crate::http::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    let json: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
    assert_eq!(json["error"], "validation_failed");
    assert_eq!(
        json["fields"]["avatar"][0],
        "file type text/plain is not allowed"
    );
    assert_eq!(json["violations"][0]["rule"], "file_type");
    assert_eq!(
        json["violations"][0]["params"]["allowed"],
        "image/png, image/jpeg"
    );
}

#[tokio::test]
async fn multipart_type_rejection_is_localized_by_the_installed_messages() {
    let state = crate::plugin::AppState::default();
    let messages = crate::handler::ValidationMessages::new(|headers, violations| {
        let language = headers
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("en")
            .to_owned();
        for violation in violations.iter_mut() {
            let text = format!("{language}:{}", violation.rule());
            violation.set_message(text);
        }
    });
    state.insert("i18n", messages).expect("messages");
    let request = Request::builder()
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=X")
        .header(header::ACCEPT_LANGUAGE, "zh-CN")
        .extension(crate::RequestContext::new("request", state))
        .body(Body::from(body(&[file(
            "avatar",
            "image/png",
            b"plain text",
        )])))
        .expect("request");
    let mut form = Multipart::from_request(request, &())
        .await
        .expect("multipart");
    let error = form.next_part(&images()).await.expect_err("not an image");
    assert_eq!(error.violations()[0].message(), "zh-CN:file_type");
    assert_eq!(error.field_errors()[0].1, "zh-CN:file_type");
}

#[tokio::test]
async fn multipart_part_without_filename_is_text_and_never_a_file() {
    let html = b"<!DOCTYPE html><html><script>alert(1)</script></html>";
    let parts = body(&[text("title", "月报".as_bytes()), text("avatar", html)]);
    let read = read_all(Body::from(parts), &images())
        .await
        .expect("text fields skip the type rule");
    assert_eq!(
        read[0],
        ("title".to_owned(), "text".to_owned(), Bytes::from("月报"))
    );
    assert_eq!(read[1].1, "text");

    let binary = body(&[text("avatar", b"\x89\xff\x00")]);
    let error = read_all(Body::from(binary), &images())
        .await
        .expect_err("text fields must be UTF-8");
    assert_eq!(error.status(), StatusCode::BAD_REQUEST);
    assert_eq!(error.code(), Some("invalid_multipart"));
}

#[tokio::test]
async fn multipart_text_fields_count_toward_max_fields_and_max_bytes() {
    let parts = body(&[
        text("title", "月报".as_bytes()),
        file("avatar", "image/png", PNG),
    ]);
    let read = read_all(Body::from(parts.clone()), &images().max_fields(2))
        .await
        .expect("two parts");
    assert_eq!(read[1].1, "image/png");

    let error = read_all(Body::from(parts), &images().max_fields(1))
        .await
        .expect_err("two parts");
    assert_eq!(error.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(error.code(), Some("too_many_fields"));
    assert_eq!(error.detail("max_fields"), Some("1"));

    let long = body(&[text("note", &[b'a'; 64])]);
    let error = read_all(Body::from(long), &FileRule::new().max_bytes(16))
        .await
        .expect_err("text over max_bytes");
    assert_eq!(error.code(), Some("file_too_large"));
    assert_eq!(error.detail("field"), Some("note"));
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
        let Some(FormPart::File(mut file)) = form.next_part(&images()).await? else {
            panic!("file part");
        };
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
    assert_eq!(detect_mime(b"name,age\nada,36\n"), "text/plain");
    assert_eq!(detect_mime("价格\n".as_bytes()), "text/plain");
    assert_eq!(detect_mime(&"价".as_bytes()[..2]), "text/plain");
    assert_eq!(detect_mime(b"a\0b"), "application/octet-stream");
    assert_eq!(detect_mime(b"\x80abc"), "application/octet-stream");
    assert_eq!(detect_mime(b""), "application/octet-stream");
}

#[test]
fn multipart_svg_is_text_plain_without_an_xml_declaration_and_text_xml_with_one() {
    let bare = b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>";
    let declared = b"<?xml version=\"1.0\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>";
    assert_eq!(detect_mime(bare), "text/plain");
    assert_eq!(detect_mime(declared), "text/xml");
}
