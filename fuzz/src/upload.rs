//! 文件上传的 multipart 解码：任意字节作为固定 boundary 的请求体，经 `Multipart::next_part` 按带字段规则的
//! `FileRule` 读到底，文件内容经 `detect_mime` 判定类型。

use kxed::axum::body::Body;
use kxed::axum::extract::FromRequest;
use kxed::axum::http::header::CONTENT_TYPE;
use kxed::axum::http::Request;
use kxed_core::{detect_mime, AppErr, FileRule, FormPart, Multipart};

const BOUNDARY: &str = "kxedfuzz";
/// 与 `detect_mime` 的预读长度相同：之后的字节不影响判定。
const SNIFF_BYTES: usize = 8192;
const DEFAULT_LIMIT: u64 = 256;
const AVATAR_LIMIT: u64 = 64;
const RESUME_LIMIT: u64 = 16_384;
const MAX_FIELDS: usize = 8;
/// 读字段时允许出现的错误码，其余错误码说明解码走到了合同之外的分支。
const EXPECTED_CODES: &[&str] = &[
    "too_many_fields",
    "file_too_large",
    "validation_failed",
    "invalid_multipart",
    "invalid_body",
];

thread_local! {
    static RUNTIME: tokio::runtime::Runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("fuzz runtime");
}

fn rule() -> FileRule {
    FileRule::new()
        .max_bytes(DEFAULT_LIMIT)
        .max_fields(MAX_FIELDS)
        .field(
            "avatar",
            FileRule::new().max_bytes(AVATAR_LIMIT).mime(&["image/*"]),
        )
        .field(
            "resume",
            FileRule::new()
                .max_bytes(RESUME_LIMIT)
                .mime(&["application/pdf"]),
        )
}

fn limit_of(field: &str) -> u64 {
    match field {
        "avatar" => AVATAR_LIMIT,
        "resume" => RESUME_LIMIT,
        _ => DEFAULT_LIMIT,
    }
}

/// 至少读出一个 part 且整个请求体读完没有错误时返回 true。
pub fn http_multipart(data: &[u8]) -> bool {
    let head = &data[..data.len().min(SNIFF_BYTES)];
    assert_eq!(detect_mime(data), detect_mime(head));
    RUNTIME.with(|runtime| runtime.block_on(read(data)))
}

async fn read(data: &[u8]) -> bool {
    let request = Request::builder()
        .header(
            CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(Body::from(data.to_vec()))
        .expect("request");
    let mut form = Multipart::from_request(request, &())
        .await
        .expect("the content type always names a boundary");
    let rule = rule();
    let mut parts = 0_usize;
    loop {
        let outcome = match form.next_part(&rule).await {
            Ok(None) => return parts > 0,
            Ok(Some(part)) => drain(part).await,
            Err(error) => Err(error),
        };
        if let Err(error) = outcome {
            let code = error.code();
            assert!(
                code.is_some_and(|code| EXPECTED_CODES.contains(&code)),
                "unexpected multipart error {code:?}: {error}"
            );
            return false;
        }
        parts += 1;
        assert!(parts <= MAX_FIELDS, "max_fields admitted {parts} parts");
    }
}

/// 读出的内容不超过所属字段的上限，文件类型落在所属字段的白名单里。
async fn drain(part: FormPart<'_>) -> Result<(), AppErr> {
    let mut file = match part {
        FormPart::Text { name, value } => {
            assert!(
                value.len() as u64 <= limit_of(&name),
                "text {name} over its limit"
            );
            return Ok(());
        }
        FormPart::File(file) => file,
    };
    let limit = limit_of(file.name());
    match file.name() {
        "avatar" => assert!(file.mime().starts_with("image/"), "{}", file.mime()),
        "resume" => assert_eq!(file.mime(), "application/pdf"),
        _ => {}
    }
    let mut read = 0_u64;
    while let Some(chunk) = file.chunk().await? {
        read += chunk.len() as u64;
        assert!(
            read <= limit,
            "file {} read {read} bytes over {limit}",
            file.name()
        );
    }
    Ok(())
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01";
const PDF: &[u8] = b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\n";

fn part(body: &mut Vec<u8>, name: &str, file_name: Option<&str>, content: &[u8]) {
    body.extend_from_slice(format!("--{BOUNDARY}\r\n").as_bytes());
    let mut disposition = format!("Content-Disposition: form-data; name=\"{name}\"");
    if let Some(file_name) = file_name {
        disposition.push_str(&format!("; filename=\"{file_name}\""));
    }
    body.extend_from_slice(disposition.as_bytes());
    body.extend_from_slice(b"\r\n\r\n");
    body.extend_from_slice(content);
    body.extend_from_slice(b"\r\n");
}

/// 合法种子：文本字段加头像与简历，以及只有一个缺省规则下的文件。
pub fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let mut signup = Vec::new();
    part(&mut signup, "name", None, "月报".as_bytes());
    part(&mut signup, "avatar", Some("a.png"), PNG);
    part(&mut signup, "resume", Some("cv.pdf"), PDF);
    signup.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    let mut note = Vec::new();
    part(&mut note, "note", Some("note.csv"), b"name,age\nada,36\n");
    note.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    vec![("http_multipart", signup), ("http_multipart", note)]
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_seed_reads_to_the_end() {
        for (_, seed) in super::seeds() {
            assert!(super::http_multipart(&seed), "{seed:?}");
        }
        assert!(!super::http_multipart(b"--kxedfuzz\r\nnot a part"));
    }
}
