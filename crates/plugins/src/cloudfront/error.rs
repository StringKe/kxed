use std::fmt;

/// CloudFront 调用失败的分类；`aws_code` 与 `request_id` 保留 AWS 原始错误码与请求号。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CloudFrontError {
    kind: CloudFrontErrorKind,
    message: String,
    aws_code: Option<String>,
    request_id: Option<String>,
}

/// 错误类别，决定调用方是改参数、重读再写、补权限还是稍后重试。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CloudFrontErrorKind {
    /// 参数不合法（`InvalidArgument` 等）。
    Invalid,
    /// 与现有状态冲突：`ETag` 过期（`PreconditionFailed`）、域名已被占用、资源仍在使用。
    Conflict,
    /// 资源不存在。
    NotFound,
    /// 凭据无效或权限不足。
    Denied,
    /// 被限流，重试后仍未成功。
    RateLimited,
    /// 网络失败或服务端 5xx，可稍后重试。
    Unavailable,
    /// 等待部署或清缓存完成超出期限。
    Timeout,
    /// 其他被拒绝的请求，或响应无法解析。
    Failed,
}

impl CloudFrontError {
    pub(crate) fn new(kind: CloudFrontErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            aws_code: None,
            request_id: None,
        }
    }

    pub(crate) fn with_aws(mut self, code: Option<String>, request_id: Option<String>) -> Self {
        self.aws_code = code;
        self.request_id = request_id;
        self
    }

    pub fn kind(&self) -> CloudFrontErrorKind {
        self.kind
    }

    /// 稳定的机器可读错误码。
    pub fn code(&self) -> &'static str {
        match self.kind {
            CloudFrontErrorKind::Invalid => "cloudfront_invalid",
            CloudFrontErrorKind::Conflict => "cloudfront_conflict",
            CloudFrontErrorKind::NotFound => "cloudfront_not_found",
            CloudFrontErrorKind::Denied => "cloudfront_denied",
            CloudFrontErrorKind::RateLimited => "cloudfront_rate_limited",
            CloudFrontErrorKind::Unavailable => "cloudfront_unavailable",
            CloudFrontErrorKind::Timeout => "cloudfront_timeout",
            CloudFrontErrorKind::Failed => "cloudfront_failed",
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    /// AWS 返回的原始错误码，如 `PreconditionFailed`、`CNAMEAlreadyExists`。
    pub fn aws_code(&self) -> Option<&str> {
        self.aws_code.as_deref()
    }

    pub fn request_id(&self) -> Option<&str> {
        self.request_id.as_deref()
    }

    /// 同一请求稍后重发可能成功：限流、网络失败与 5xx。客户端内部已按此重试过，调用方决定是否把整步排到稍后。
    pub fn is_retryable(&self) -> bool {
        matches!(
            self.kind,
            CloudFrontErrorKind::RateLimited | CloudFrontErrorKind::Unavailable
        )
    }

    /// `ETag` 过期（CloudFront 的 `PreconditionFailed`、KeyValueStore 的 `ConflictException`），重读后再写即可。
    pub fn is_stale_etag(&self) -> bool {
        matches!(
            self.aws_code.as_deref(),
            Some("PreconditionFailed" | "ConflictException")
        )
    }
}

impl fmt::Display for CloudFrontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code(), self.message)?;
        if let Some(id) = &self.request_id {
            write!(f, " (request id {id})")?;
        }
        Ok(())
    }
}

impl std::error::Error for CloudFrontError {}

impl From<crate::aws_sigv4::AwsSigV4Error> for CloudFrontError {
    fn from(error: crate::aws_sigv4::AwsSigV4Error) -> Self {
        Self::new(CloudFrontErrorKind::Invalid, error.to_string())
    }
}
