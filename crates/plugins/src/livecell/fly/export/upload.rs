use crate::session::Session;
use kxed_core::{AppErr, FileRule, FormPart, Multipart};
use kxed_livecell::fly::resource::transfer::sheet::MAX_IMPORT_BYTES;

pub(super) enum Upload {
    File {
        filename: Option<String>,
        bytes: Vec<u8>,
    },
    /// 请求体在文件读完前超过了 `server.http.max_body_bytes`。
    TooLarge,
}

/// 读到文件之前先核对表单里排在前面的 session CSRF 令牌。文件最多读到上限多一个字节就停，超限由 Fly 按同一个上限判定并给出结果页，剩下的请求体不再读。
pub(super) async fn read_upload(mut form: Multipart, session: &Session) -> Result<Upload, AppErr> {
    let rule = FileRule::new()
        .max_fields(4)
        .field("csrf", FileRule::new().max_bytes(256));
    let mut verified = false;
    // multipart 解析会先读进已到达的请求体，超限可能发生在 CSRF 字段交出之前；结果页不写入任何数据，因此不以核对过 CSRF 为前提。
    // 中途断连同样是 `invalid_body`（客户端已收不到响应）；准入层只在确实超限时保留 handler 的 413，超时与预算耗尽改写成自己的状态码。
    let read_failed = |error: AppErr| match error.code() {
        Some("invalid_body") => Ok(Upload::TooLarge),
        _ => Err(error),
    };
    loop {
        let part = match form.next_part(&rule).await {
            Ok(Some(part)) => part,
            Ok(None) => break,
            Err(error) => return read_failed(error),
        };
        match part {
            FormPart::Text { name, value } if name == "csrf" => {
                crate::session::verify_csrf(session, &value)
                    .await
                    .map_err(AppErr::from)?;
                verified = true;
            }
            FormPart::File(_) if !verified => {
                return Err(AppErr::forbidden().with_code("csrf_rejected"));
            }
            FormPart::File(mut file) if file.name() == "file" => {
                let filename = {
                    let raw = file.file_name().trim();
                    (!raw.is_empty()).then(|| raw.to_owned())
                };
                let mut bytes = Vec::new();
                loop {
                    match file.chunk().await {
                        Ok(Some(chunk)) => bytes.extend_from_slice(&chunk),
                        Ok(None) => break,
                        Err(error) => return read_failed(error),
                    }
                    if bytes.len() > MAX_IMPORT_BYTES {
                        bytes.truncate(MAX_IMPORT_BYTES + 1);
                        break;
                    }
                }
                return Ok(Upload::File { filename, bytes });
            }
            _ => {}
        }
    }
    Err(AppErr::bad_request("missing upload file").with_code("invalid_upload"))
}
