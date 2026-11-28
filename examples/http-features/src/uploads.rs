use kxed::http::extract::{FileRule, FormPart, Multipart};
use kxed::prelude::*;

/// 请求总量另由 `server.http.max_body_bytes` 约束。
pub(crate) const MAX_PART_BYTES: u64 = 64 * 1024;

#[derive(Serialize)]
pub(crate) struct ReceivedField {
    name: String,
    file_name: Option<String>,
    mime: Option<&'static str>,
    bytes: usize,
}

#[derive(Serialize)]
pub(crate) struct Received {
    fields: Vec<ReceivedField>,
}

/// 文件按块读取，不整段读进内存。超过上限是 413，类型不在白名单是 422，格式错误经 `?` 是 400 `invalid_multipart`。
pub(crate) async fn receive(mut form: Multipart) -> Result<Json<Received>, AppErr> {
    let rule = FileRule::new()
        .max_bytes(MAX_PART_BYTES)
        .max_fields(8)
        .mime(&["image/png", "image/jpeg", "application/pdf", "text/plain"]);
    let mut fields = Vec::new();
    while let Some(part) = form.next_part(&rule).await? {
        fields.push(match part {
            FormPart::Text { name, value } => ReceivedField {
                name,
                file_name: None,
                mime: None,
                bytes: value.len(),
            },
            FormPart::File(mut file) => {
                let mut bytes = 0;
                while let Some(chunk) = file.chunk().await? {
                    bytes += chunk.len();
                }
                ReceivedField {
                    name: file.name().to_owned(),
                    file_name: Some(file.file_name().to_owned()),
                    mime: Some(file.mime()),
                    bytes,
                }
            }
        });
    }
    Ok(Json(Received { fields }))
}
