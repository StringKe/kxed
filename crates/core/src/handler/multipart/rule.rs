use crate::handler::AppErr;
use axum::http::StatusCode;

/// [`super::Multipart::next_file`] 的上传规则。不设的项不限制；请求体总量另受 `server.http.max_body_bytes` 约束。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileRule {
    max_bytes: Option<u64>,
    max_fields: Option<usize>,
    mime: Vec<String>,
}

impl FileRule {
    pub fn new() -> Self {
        Self::default()
    }

    /// 单个 part 的字节上限。
    #[must_use]
    pub fn max_bytes(mut self, bytes: u64) -> Self {
        self.max_bytes = Some(bytes);
        self
    }

    /// 整个请求的 part 个数上限，文本字段也计入。
    #[must_use]
    pub fn max_fields(mut self, count: usize) -> Self {
        self.max_fields = Some(count);
        self
    }

    /// 允许的类型，精确值（`image/png`）或大类通配（`image/*`）。按内容判定的类型匹配，SVG 判定不出 `image/*`，因此总被拒绝；
    /// 认不出的 UTF-8 文本判为 `text/plain`，其余判为 `application/octet-stream`。
    #[must_use]
    pub fn mime(mut self, types: &[&str]) -> Self {
        self.mime = types.iter().map(|ty| ty.to_ascii_lowercase()).collect();
        self
    }

    pub(super) fn limit(&self) -> Option<u64> {
        self.max_bytes
    }

    pub(super) fn check_count(&self, parts: usize) -> Result<(), AppErr> {
        match self.max_fields {
            Some(max) if parts > max => Err(AppErr::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                format!("multipart body has more than {max} fields"),
            )
            .with_code("too_many_fields")
            .with_detail("max_fields", max.to_string())),
            _ => Ok(()),
        }
    }

    pub(super) fn check_size(limit: Option<u64>, field: &str, read: u64) -> Result<(), AppErr> {
        match limit {
            Some(max) if read > max => Err(AppErr::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                format!("field {field} is larger than {max} bytes"),
            )
            .with_code("file_too_large")
            .with_detail("field", field)
            .with_detail("max_bytes", max.to_string())),
            _ => Ok(()),
        }
    }

    /// 与 `Valid` 的 422 同一 `error` 码与 `fields` 形状，客户端按字段显示。
    pub(super) fn check_type(&self, field: &str, mime: &str) -> Result<(), AppErr> {
        if self.mime.is_empty() || self.mime.iter().any(|allowed| matches(allowed, mime)) {
            return Ok(());
        }
        Err(AppErr::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "request validation failed",
        )
        .with_code("validation_failed")
        .with_field_error(field, format!("file type {mime} is not allowed")))
    }
}

fn matches(allowed: &str, mime: &str) -> bool {
    match allowed.strip_suffix("/*") {
        Some(group) => mime
            .split_once('/')
            .is_some_and(|(actual, _)| actual == group),
        None => allowed == mime,
    }
}
