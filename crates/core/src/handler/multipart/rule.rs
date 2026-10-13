use crate::handler::violation::{validation_failed, Localizer};
use crate::handler::{AppErr, FieldViolation};
use axum::http::StatusCode;

/// [`super::Multipart::next_part`] 的上传规则。不设的项不限制；请求体总量另受 `server.http.max_body_bytes` 约束。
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

    /// 单个 part 的字节上限，文件与文本字段都受它约束。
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

    /// 文件允许的类型，精确值（`image/png`）或大类通配（`image/*`），按 [`super::detect_mime`] 判定的类型匹配；
    /// SVG 判定不出 `image/*`，因此总被拒绝。文本字段不查类型。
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

    /// 与 `Valid` 的 422 同一形状：规则 code `file_type`，参数 `mime` 与逗号分隔的 `allowed`，文案按请求语言改写。
    pub(super) fn check_type(
        &self,
        field: &str,
        mime: &str,
        localizer: Option<&Localizer>,
    ) -> Result<(), AppErr> {
        if self.mime.is_empty() || self.mime.iter().any(|allowed| matches(allowed, mime)) {
            return Ok(());
        }
        let mut violations = [FieldViolation::new(
            field,
            FILE_TYPE_RULE,
            vec![("mime", mime.to_owned()), ("allowed", self.mime.join(", "))],
            format!("file type {mime} is not allowed"),
        )];
        if let Some(localizer) = localizer {
            localizer.rewrite(&mut violations);
        }
        Err(validation_failed(violations.into()))
    }
}

/// 类型不在白名单时的规则 code，Fluent key 是 `validation-file-type`。
const FILE_TYPE_RULE: &str = "file_type";

fn matches(allowed: &str, mime: &str) -> bool {
    match allowed.strip_suffix("/*") {
        Some(group) => mime
            .split_once('/')
            .is_some_and(|(actual, _)| actual == group),
        None => allowed == mime,
    }
}
