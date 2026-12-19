use std::fmt;

/// DNS 记录写入失败的分类。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DnsError {
    /// 记录名、值、owner 标记或参数组合不合法。
    Invalid(String),
    /// 同名记录不属于本 owner，或与已有记录互斥；未做任何改动。
    Conflict(String),
    /// 找不到托管区。
    NotFound(String),
    /// 该服务商不支持请求的记录形态或选项。
    Unsupported(String),
    /// 凭据无效或权限不足。
    Denied(String),
    /// 网络失败、限流或服务端 5xx，可稍后重试。
    Unavailable(String),
    /// 服务商拒绝了请求，或响应无法解析。
    Failed(String),
    /// Route53 变更在期限内未达 `INSYNC`。
    Timeout(String),
}

impl DnsError {
    /// 稳定的机器可读错误码。
    pub fn code(&self) -> &'static str {
        match self {
            Self::Invalid(_) => "dns_invalid",
            Self::Conflict(_) => "dns_conflict",
            Self::NotFound(_) => "dns_not_found",
            Self::Unsupported(_) => "dns_unsupported",
            Self::Denied(_) => "dns_denied",
            Self::Unavailable(_) => "dns_unavailable",
            Self::Failed(_) => "dns_failed",
            Self::Timeout(_) => "dns_timeout",
        }
    }

    fn message(&self) -> &str {
        match self {
            Self::Invalid(m)
            | Self::Conflict(m)
            | Self::NotFound(m)
            | Self::Unsupported(m)
            | Self::Denied(m)
            | Self::Unavailable(m)
            | Self::Failed(m)
            | Self::Timeout(m) => m,
        }
    }
}

impl fmt::Display for DnsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code(), self.message())
    }
}

impl std::error::Error for DnsError {}

impl From<crate::aws_sigv4::AwsSigV4Error> for DnsError {
    fn from(error: crate::aws_sigv4::AwsSigV4Error) -> Self {
        Self::Invalid(error.to_string())
    }
}
