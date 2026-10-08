use kxed::axum::http::StatusCode;
use kxed::extract::{Multipart, MultipartError};
use kxed::prelude::*;

/// 请求总量由 `server.http.max_body_bytes` 约束，单个字段的大小与字段数由 handler 在读取循环里自己累计。
pub(crate) const MAX_FIELD_BYTES: usize = 64 * 1024;
pub(crate) const MAX_FIELDS: usize = 8;

#[derive(Serialize)]
pub(crate) struct ReceivedField {
    name: String,
    file_name: Option<String>,
    bytes: usize,
}

#[derive(Serialize)]
pub(crate) struct Received {
    fields: Vec<ReceivedField>,
}

/// 按块读取每个字段，超过上限时立即返回 413，不把整个字段读进内存。
pub(crate) async fn receive(mut form: Multipart) -> Result<Json<Received>, AppErr> {
    let mut fields = Vec::new();
    while let Some(mut field) = form.next_field().await.map_err(malformed)? {
        if fields.len() == MAX_FIELDS {
            return Err(too_large(
                "upload_too_many_fields",
                format!("at most {MAX_FIELDS} fields"),
            ));
        }
        let name = field.name().unwrap_or_default().to_owned();
        let file_name = field.file_name().map(str::to_owned);
        let mut bytes = 0;
        while let Some(chunk) = field.chunk().await.map_err(malformed)? {
            bytes += chunk.len();
            if bytes > MAX_FIELD_BYTES {
                return Err(too_large(
                    "upload_field_too_large",
                    format!("field {name} exceeds {MAX_FIELD_BYTES} bytes"),
                ));
            }
        }
        fields.push(ReceivedField {
            name,
            file_name,
            bytes,
        });
    }
    Ok(Json(Received { fields }))
}

/// 解析失败与请求体超出 `max_body_bytes` 都在这里，状态码取 axum 给出的 400 或 413。
fn malformed(error: MultipartError) -> AppErr {
    AppErr::new(error.status(), error.body_text())
}

fn too_large(code: &'static str, message: String) -> AppErr {
    AppErr::new(StatusCode::PAYLOAD_TOO_LARGE, message).with_code(code)
}
