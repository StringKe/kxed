use super::super::*;
use super::{PNG, body, file, read_all, text};
use crate::http::body::Body;

const PDF: &[u8] = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n1 0 obj\n<<>>\nendobj\n";

/// 头像只收 2 KiB 以内的图片，简历只收 PDF 且可以更大，其余字段用 64 字节的缺省。
fn signup() -> FileRule {
    FileRule::new()
        .max_bytes(64)
        .max_fields(4)
        .field(
            "avatar",
            FileRule::new()
                .max_bytes(2048)
                .mime(&["image/png", "image/jpeg"]),
        )
        .field(
            "resume",
            FileRule::new().max_bytes(8192).mime(&["application/pdf"]),
        )
}

#[tokio::test]
async fn each_field_is_checked_against_its_own_rule() {
    let parts = body(&[
        text("name", b"ada"),
        file("avatar", "image/png", PNG),
        file("resume", "application/pdf", PDF),
    ]);
    let read = read_all(Body::from(parts), &signup())
        .await
        .expect("every part fits its field rule");
    assert_eq!(read[1].1, "image/png");
    assert_eq!(read[2].1, "application/pdf");
}

#[tokio::test]
async fn a_type_allowed_for_another_field_is_still_rejected() {
    let parts = body(&[file("avatar", "image/png", PDF)]);
    let error = read_all(Body::from(parts), &signup())
        .await
        .expect_err("a PDF is not an avatar");
    assert_eq!(error.code(), Some("validation_failed"));
    let violation = &error.violations()[0];
    assert_eq!(violation.param("mime"), Some("application/pdf"));
    assert_eq!(violation.param("allowed"), Some("image/png, image/jpeg"));
}

#[tokio::test]
async fn sizes_follow_the_field_rule_and_the_default_covers_the_rest() {
    let mut large_png = PNG.to_vec();
    large_png.extend(vec![0_u8; 4096]);
    let parts = body(&[file("avatar", "image/png", &large_png)]);
    let error = read_all(Body::from(parts), &signup())
        .await
        .expect_err("the avatar limit is 2 KiB");
    assert_eq!(error.code(), Some("file_too_large"));
    assert_eq!(error.detail("max_bytes"), Some("2048"));

    let mut long_pdf = PDF.to_vec();
    long_pdf.extend(vec![b' '; 4096]);
    let parts = body(&[file("resume", "application/pdf", &long_pdf)]);
    read_all(Body::from(parts), &signup())
        .await
        .expect("the resume limit is larger than the default");

    let parts = body(&[text("bio", &[b'a'; 65])]);
    let error = read_all(Body::from(parts), &signup())
        .await
        .expect_err("unlisted fields use the default limit");
    assert_eq!(error.detail("field"), Some("bio"));
    assert_eq!(error.detail("max_bytes"), Some("64"));
}

#[test]
fn a_field_rule_written_twice_keeps_the_last_one() {
    let rule = FileRule::new()
        .field("avatar", FileRule::new().max_bytes(1))
        .field("avatar", FileRule::new().max_bytes(2));
    assert_eq!(rule.limits_for("avatar").limit(), Some(2));
    assert_eq!(rule.limits_for("other").limit(), None);
}
