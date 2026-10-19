use super::rule::{FieldLimits, FileRule};
use crate::handler::violation::Localizer;
use crate::handler::AppErr;
use axum::body::Bytes;
use axum::extract::multipart::Field;
use axum::http::StatusCode;
use bytes::BytesMut;

/// 判定类型时预读的字节数；infer 的匹配器只看文件开头，Office 这类 zip 容器也在这个范围内。
const SNIFF_BYTES: usize = 8192;

/// [`super::Multipart::next_part`] 返回的一个 part。part 头带 `filename` 的是文件，已按 [`FileRule`] 判定类型；
/// 其余是文本字段，整读成字符串。客户端去掉 `filename` 的上传因此只会以文本出现，不会绕过类型规则成为文件。
#[derive(Debug)]
pub enum FormPart<'a> {
    Text { name: String, value: String },
    File(Box<FilePart<'a>>),
}

/// 一个已判定类型的上传文件，内容经 [`FilePart::chunk`] 流式读取；读取中累计字节数，超过 `max_bytes` 时返回 413 `file_too_large`。
#[derive(Debug)]
pub struct FilePart<'a> {
    field: Field<'a>,
    label: String,
    head: Option<Bytes>,
    mime: &'static str,
    read: u64,
    limit: Option<u64>,
}

impl<'a> FormPart<'a> {
    pub(super) async fn read(
        mut field: Field<'a>,
        rule: &FieldLimits,
        localizer: Option<&Localizer>,
    ) -> Result<Self, AppErr> {
        let label = field.name().unwrap_or_default().to_owned();
        if field.file_name().is_none() {
            let mut value = Vec::new();
            while let Some(chunk) = field.chunk().await? {
                value.extend_from_slice(&chunk);
                FileRule::check_size(rule.limit(), &label, value.len() as u64)?;
            }
            let value = String::from_utf8(value).map_err(|_| {
                AppErr::new(
                    StatusCode::BAD_REQUEST,
                    format!("field {label} is not valid UTF-8"),
                )
                .with_code("invalid_multipart")
            })?;
            return Ok(Self::Text { name: label, value });
        }
        let mut head = BytesMut::new();
        while head.len() < SNIFF_BYTES {
            let Some(chunk) = field.chunk().await? else {
                break;
            };
            head.extend_from_slice(&chunk);
            FileRule::check_size(rule.limit(), &label, head.len() as u64)?;
        }
        let head = head.freeze();
        let mime = detect_mime(&head);
        rule.check_type(&label, mime, localizer)?;
        Ok(Self::File(Box::new(FilePart {
            field,
            label,
            read: head.len() as u64,
            head: (!head.is_empty()).then_some(head),
            mime,
            limit: rule.limit(),
        })))
    }
}

impl FilePart<'_> {
    /// 表单里的字段名。
    pub fn name(&self) -> &str {
        &self.label
    }

    /// 客户端给的文件名，只用于显示；存储路径不要直接用它。
    pub fn file_name(&self) -> &str {
        self.field.file_name().unwrap_or_default()
    }

    /// [`FileRule::max_bytes`] 设的上限，没设时 `None`；读取已按它截断，是内容字节数的上界。
    pub fn max_bytes(&self) -> Option<u64> {
        self.limit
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
}

/// 按内容前 8 KiB 判定类型。HTML、以 `<?xml` 开头的 XML（含带声明的 SVG）判为 `text/html`、`text/xml`；其余认不出的 UTF-8 文本（含 CSV、JSON、不带声明的 SVG）判为 `text/plain`，非文本是 `application/octet-stream`。
/// Livecell 上传通道用同一个判定改写浏览器申报的类型。
pub fn detect_mime(content: &[u8]) -> &'static str {
    let head = &content[..content.len().min(SNIFF_BYTES)];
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
