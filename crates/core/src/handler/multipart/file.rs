use super::rule::FileRule;
use crate::handler::AppErr;
use axum::body::Bytes;
use axum::extract::multipart::Field;
use axum::http::StatusCode;
use bytes::BytesMut;

/// 判定类型时预读的字节数；infer 的匹配器只看文件开头，Office 这类 zip 容器也在这个范围内。
const SNIFF_BYTES: usize = 8192;

/// [`super::Multipart::next_file`] 返回的一个 part：已按规则判定类型，内容经 [`UploadedFile::chunk`] 流式读取，
/// 读取中累计字节数，超过 `max_bytes` 时返回 413 `file_too_large`。
#[derive(Debug)]
pub struct UploadedFile<'a> {
    field: Field<'a>,
    label: String,
    head: Option<Bytes>,
    mime: &'static str,
    read: u64,
    limit: Option<u64>,
}

impl<'a> UploadedFile<'a> {
    pub(super) async fn sniff(mut field: Field<'a>, rule: &FileRule) -> Result<Self, AppErr> {
        let label = field.name().unwrap_or("file").to_owned();
        let mut head = BytesMut::new();
        while head.len() < SNIFF_BYTES {
            let Some(chunk) = field.chunk().await? else {
                break;
            };
            head.extend_from_slice(&chunk);
            FileRule::check_size(rule.limit(), &label, head.len() as u64)?;
        }
        let head = head.freeze();
        let mime = detect(&head[..head.len().min(SNIFF_BYTES)]);
        if field.file_name().is_some() {
            rule.check_type(&label, mime)?;
        }
        Ok(Self {
            field,
            label,
            read: head.len() as u64,
            head: (!head.is_empty()).then_some(head),
            mime,
            limit: rule.limit(),
        })
    }

    /// 表单里的字段名。
    pub fn name(&self) -> Option<&str> {
        self.field.name()
    }

    /// 客户端给的文件名，只用于显示；存储路径不要直接用它。文本字段没有文件名。
    pub fn file_name(&self) -> Option<&str> {
        self.field.file_name()
    }

    /// 按内容判定的类型，存储与响应的 `Content-Type` 用它。
    pub fn mime(&self) -> &'static str {
        self.mime
    }

    /// part 头里客户端自报的 `Content-Type`，不可信。
    pub fn declared_content_type(&self) -> Option<&str> {
        self.field.content_type()
    }

    /// 下一块内容，读完返回 `None`。中途出错后不要再读，已写出的内容由调用方丢弃或 abort。
    pub async fn chunk(&mut self) -> Result<Option<Bytes>, AppErr> {
        if let Some(head) = self.head.take() {
            return Ok(Some(head));
        }
        let Some(chunk) = self.field.chunk().await? else {
            return Ok(None);
        };
        self.read += chunk.len() as u64;
        FileRule::check_size(self.limit, &self.label, self.read)?;
        Ok(Some(chunk))
    }

    /// 整个内容读进内存，只用于 `max_bytes` 限得住的小文件。
    pub async fn bytes(mut self) -> Result<Bytes, AppErr> {
        let mut all = BytesMut::new();
        while let Some(chunk) = self.chunk().await? {
            all.extend_from_slice(&chunk);
        }
        Ok(all.freeze())
    }

    /// 文本字段的值；不是 UTF-8 时是 400 `invalid_multipart`。
    pub async fn text(self) -> Result<String, AppErr> {
        let label = self.label.clone();
        String::from_utf8(self.bytes().await?.into()).map_err(|_| {
            AppErr::new(
                StatusCode::BAD_REQUEST,
                format!("field {label} is not valid UTF-8"),
            )
            .with_code("invalid_multipart")
        })
    }
}

/// 认不出的内容里，UTF-8 文本（含 CSV、JSON、SVG）判为 `text/plain`，其余是 `application/octet-stream`。
pub(super) fn detect(head: &[u8]) -> &'static str {
    if let Some(kind) = infer::get(head) {
        return kind.mime_type();
    }
    let text = match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(error) => error.error_len().is_none(),
    };
    if text && !head.is_empty() && !head.contains(&0) {
        "text/plain"
    } else {
        "application/octet-stream"
    }
}
