//! 内存构建的 RFC 7578 `multipart/form-data` 请求体：支持 `HttpFake` 断言与安全重试重放，不依赖流式不可克隆体。

use bytes::{BufMut, Bytes, BytesMut};
use std::sync::atomic::{AtomicU64, Ordering};

static BOUNDARY_SEQ: AtomicU64 = AtomicU64::new(1);

/// 单个 `multipart/form-data` 分段（文本字段或二进制文件）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MultipartPart {
    name: String,
    filename: Option<String>,
    content_type: Option<String>,
    body: Bytes,
}

impl MultipartPart {
    /// 构造普通文本字段分段。
    pub fn text(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            filename: None,
            content_type: None,
            body: Bytes::from(value.into()),
        }
    }

    /// 构造二进制字节分段。
    pub fn bytes(name: impl Into<String>, data: impl Into<Bytes>) -> Self {
        Self {
            name: name.into(),
            filename: None,
            content_type: Some("application/octet-stream".to_owned()),
            body: data.into(),
        }
    }

    /// 构造带文件名与可选 MIME 类型的文件分段。
    pub fn file(
        name: impl Into<String>,
        filename: impl Into<String>,
        content_type: Option<&str>,
        data: impl Into<Bytes>,
    ) -> Self {
        Self {
            name: name.into(),
            filename: Some(filename.into()),
            content_type: Some(
                content_type
                    .unwrap_or("application/octet-stream")
                    .to_owned(),
            ),
            body: data.into(),
        }
    }

    /// 覆盖分段的文件名。
    #[must_use]
    pub fn with_filename(mut self, filename: impl Into<String>) -> Self {
        self.filename = Some(filename.into());
        self
    }

    /// 覆盖分段的 `Content-Type`。
    #[must_use]
    pub fn with_content_type(mut self, content_type: impl Into<String>) -> Self {
        self.content_type = Some(content_type.into());
        self
    }
}

/// 可重放的内存 `multipart/form-data` 表单构造器。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MultipartForm {
    parts: Vec<MultipartPart>,
}

impl MultipartForm {
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn text(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.parts.push(MultipartPart::text(name, value));
        self
    }

    #[must_use]
    pub fn bytes(mut self, name: impl Into<String>, data: impl Into<Bytes>) -> Self {
        self.parts.push(MultipartPart::bytes(name, data));
        self
    }

    #[must_use]
    pub fn file(
        mut self,
        name: impl Into<String>,
        filename: impl Into<String>,
        content_type: Option<&str>,
        data: impl Into<Bytes>,
    ) -> Self {
        self.parts
            .push(MultipartPart::file(name, filename, content_type, data));
        self
    }

    #[must_use]
    pub fn part(mut self, part: MultipartPart) -> Self {
        self.parts.push(part);
        self
    }

    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// 编码为 `(content_type_header, body_bytes)`；非法字段名或含 CR/LF 的 `Content-Type` 会返回错误。
    pub fn encode(&self) -> Result<(String, Bytes), String> {
        let boundary = pick_boundary(&self.parts);
        let mut out = BytesMut::new();
        for part in &self.parts {
            if part.name.is_empty() {
                return Err("multipart part name must not be empty".to_owned());
            }
            out.put_slice(b"--");
            out.put_slice(boundary.as_bytes());
            out.put_slice(b"\r\nContent-Disposition: form-data; name=\"");
            out.put_slice(escape_disposition_param(&part.name).as_bytes());
            out.put_slice(b"\"");
            if let Some(filename) = &part.filename {
                out.put_slice(b"; filename=\"");
                out.put_slice(escape_disposition_param(filename).as_bytes());
                out.put_slice(b"\"");
            }
            out.put_slice(b"\r\n");
            if let Some(content_type) = &part.content_type {
                if content_type.contains(['\r', '\n', '\0']) || content_type.trim().is_empty() {
                    return Err("multipart content-type contains invalid characters".to_owned());
                }
                out.put_slice(b"Content-Type: ");
                out.put_slice(content_type.as_bytes());
                out.put_slice(b"\r\n");
            }
            out.put_slice(b"\r\n");
            out.put_slice(&part.body);
            out.put_slice(b"\r\n");
        }
        out.put_slice(b"--");
        out.put_slice(boundary.as_bytes());
        out.put_slice(b"--\r\n");
        Ok((
            format!("multipart/form-data; boundary={boundary}"),
            out.freeze(),
        ))
    }
}

fn escape_disposition_param(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '"' => out.push_str("%22"),
            '\r' => out.push_str("%0D"),
            '\n' => out.push_str("%0A"),
            other => out.push(other),
        }
    }
    out
}

fn pick_boundary(parts: &[MultipartPart]) -> String {
    let mut seq = BOUNDARY_SEQ.fetch_add(1, Ordering::Relaxed);
    loop {
        let candidate = format!("kxedform{seq:016x}");
        let needle = candidate.as_bytes();
        let collides = parts.iter().any(|part| {
            part.body
                .windows(needle.len())
                .any(|window| window == needle)
        });
        if !collides {
            return candidate;
        }
        seq = BOUNDARY_SEQ.fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::MultipartForm;

    #[test]
    fn encodes_text_and_file_parts_with_escaped_params() {
        let (ct, body) = MultipartForm::new()
            .text("caption", "hello")
            .file(
                "photo",
                "a\"b\nc.png",
                Some("image/png"),
                b"PNGDATA".as_slice(),
            )
            .encode()
            .unwrap();
        assert!(ct.starts_with("multipart/form-data; boundary=kxedform"));
        let text = String::from_utf8(body.to_vec()).unwrap();
        assert!(text.contains("name=\"caption\"\r\n\r\nhello\r\n"));
        assert!(text.contains("name=\"photo\"; filename=\"a%22b%0Ac.png\"\r\n"));
        assert!(text.contains("Content-Type: image/png\r\n\r\nPNGDATA\r\n"));
    }

    #[test]
    fn rejects_invalid_content_type_and_empty_name() {
        assert!(MultipartForm::new().text("", "v").encode().is_err());
        let bad =
            MultipartForm::new().file("f", "a.txt", Some("text/plain\r\nX: 1"), b"x".as_slice());
        assert!(bad.encode().is_err());
    }
}
