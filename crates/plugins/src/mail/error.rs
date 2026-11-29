use kxed_core::{call_failure_status, AppErr, CallFailure, FailureClass, StatusCode};
use lettre::transport::smtp::response::Code;

/// 一次邮件构造、附件拉取或 SMTP 投递的失败。
/// `Display` 保留排障上下文供日志与死信记录；转成 [`AppErr`] 时响应体只输出固定安全文案，不回显上游地址或凭据。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MailError {
    /// 邮件参数、地址格式、Header 注入防护、收件人总数或附件体积校验未通过，重试不会成功。
    #[error("mail request is invalid: {reason}")]
    InvalidRequest { reason: String },
    /// 对象存储中指定的附件对象不存在，重试不会成功。
    #[error("mail attachment object not found: {key}")]
    AttachmentNotFound { key: String },
    /// 拉取附件时对象存储暂时不可用（超时、限流或 5xx），可退避重试。
    #[error("mail attachment store is unavailable: {reason}")]
    AttachmentUnavailable { reason: String },
    /// 拉取附件发生不可恢复错误（例如权限拒绝或存储未注册）。
    #[error("mail attachment could not be loaded: {reason}")]
    AttachmentFailed { reason: String },
    /// 渲染 HTML 模板失败或未安装 `TemplatesPlugin`。
    #[error("mail template render failed: {reason}")]
    TemplateFailed { reason: String },
    /// 调用方的剩余期限在发送前已经耗尽，邮件未发出。
    #[error("mail was not sent: caller deadline exceeded")]
    DeadlineExceeded,
    /// SMTP 建连、TLS 握手或连接池关闭导致邮件未发出，可退避重试。
    #[error("mail transport is unavailable: {reason}")]
    Unavailable { reason: String },
    /// SMTP 服务端返回 4xx 临时错误，邮件未被接收，可退避重试。
    #[error("smtp transient error ({}): {reason}", status.map_or_else(|| "4xx".to_owned(), |code| code.to_string()))]
    Transient { status: Option<u16>, reason: String },
    /// 发送超过 `mail.send_timeout` 或调用方剩余期限，对方可能已经接收。
    #[error("mail delivery timed out: {reason}")]
    Timeout { reason: String },
    /// 发送途中发生网络 I/O 中断或响应解析失败，结局未知。
    #[error("mail delivery was interrupted: {reason}")]
    Interrupted { reason: String },
    /// SMTP 服务端返回 5xx 永久拒收或认证失败，重试不会成功。
    #[error("smtp permanent rejection ({}): {reason}", status.map_or_else(|| "5xx".to_owned(), |code| code.to_string()))]
    Rejected { status: Option<u16>, reason: String },
}

impl MailError {
    pub(crate) fn invalid_request(reason: impl Into<String>) -> Self {
        Self::InvalidRequest {
            reason: reason.into(),
        }
    }

    pub(crate) fn from_smtp(error: &lettre::transport::smtp::Error) -> Self {
        let status = error.status().map(smtp_code_number);
        let reason = error.to_string();
        if error.is_permanent() {
            return Self::Rejected { status, reason };
        }
        if error.is_transient() {
            return Self::Transient { status, reason };
        }
        if error.is_timeout() {
            return Self::Timeout { reason };
        }
        if error.is_tls() || error.is_transport_shutdown() || reason.starts_with("Connection error")
        {
            return Self::Unavailable { reason };
        }
        Self::Interrupted { reason }
    }

    /// SMTP 服务端返回了 3 位数字状态码时返回该状态码。
    pub fn smtp_status(&self) -> Option<u16> {
        match self {
            Self::Transient { status, .. } | Self::Rejected { status, .. } => *status,
            _ => None,
        }
    }

    /// 临时错误或结局未知错误返回 `true`，适合按指数退避重试。
    pub fn is_retryable(&self) -> bool {
        matches!(
            self.class(),
            FailureClass::NotExecuted | FailureClass::Indeterminate
        )
    }

    /// 永久错误（参数校验失败、5xx 拒收、附件不存在等）返回 `true`，不应重试。
    pub fn is_permanent(&self) -> bool {
        self.class() == FailureClass::Settled
    }

    pub(crate) fn metric_outcome(&self) -> &'static str {
        match self {
            Self::InvalidRequest { .. } => "invalid",
            Self::AttachmentNotFound { .. }
            | Self::AttachmentUnavailable { .. }
            | Self::AttachmentFailed { .. } => "attachment_failed",
            Self::TemplateFailed { .. } => "template_failed",
            Self::DeadlineExceeded | Self::Timeout { .. } => "timeout",
            Self::Unavailable { .. } | Self::Transient { .. } => "transient",
            Self::Interrupted { .. } => "interrupted",
            Self::Rejected { .. } => "rejected",
        }
    }

    fn http_status(&self) -> StatusCode {
        match self {
            Self::InvalidRequest { .. } => StatusCode::BAD_REQUEST,
            Self::AttachmentNotFound { .. } => StatusCode::NOT_FOUND,
            Self::AttachmentFailed { .. } | Self::TemplateFailed { .. } => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
            Self::Timeout { .. } => StatusCode::GATEWAY_TIMEOUT,
            Self::Interrupted { .. } | Self::Rejected { .. } => StatusCode::BAD_GATEWAY,
            Self::AttachmentUnavailable { .. }
            | Self::DeadlineExceeded
            | Self::Unavailable { .. }
            | Self::Transient { .. } => StatusCode::SERVICE_UNAVAILABLE,
        }
    }

    fn public_message(&self) -> &'static str {
        match self {
            Self::InvalidRequest { .. } => "mail request is invalid",
            Self::AttachmentNotFound { .. } => "mail attachment was not found",
            Self::AttachmentUnavailable { .. } => "mail attachment storage is unavailable",
            Self::AttachmentFailed { .. } => "mail attachment could not be loaded",
            Self::TemplateFailed { .. } => "mail template could not be rendered",
            Self::DeadlineExceeded | Self::Unavailable { .. } | Self::Transient { .. } => {
                "mail service is unavailable"
            }
            Self::Timeout { .. } => "mail delivery timed out",
            Self::Interrupted { .. } => "mail delivery did not complete",
            Self::Rejected { .. } => "mail was rejected by the upstream server",
        }
    }
}

fn smtp_code_number(code: Code) -> u16 {
    u16::from(code.severity as u8) * 100
        + u16::from(code.category as u8) * 10
        + u16::from(code.detail as u8)
}

impl CallFailure for MailError {
    fn code(&self) -> &'static str {
        match self {
            Self::InvalidRequest { .. } => "mail_invalid_request",
            Self::AttachmentNotFound { .. } => "mail_attachment_not_found",
            Self::AttachmentUnavailable { .. } => "mail_attachment_unavailable",
            Self::AttachmentFailed { .. } => "mail_attachment_failed",
            Self::TemplateFailed { .. } => "mail_template_failed",
            Self::DeadlineExceeded => "mail_deadline_exceeded",
            Self::Unavailable { .. } | Self::Transient { .. } => "mail_unavailable",
            Self::Timeout { .. } => "mail_timeout",
            Self::Interrupted { .. } => "mail_interrupted",
            Self::Rejected { .. } => "mail_rejected",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::AttachmentUnavailable { .. }
            | Self::DeadlineExceeded
            | Self::Unavailable { .. }
            | Self::Transient { .. } => FailureClass::NotExecuted,
            Self::Timeout { .. } | Self::Interrupted { .. } => FailureClass::Indeterminate,
            Self::InvalidRequest { .. }
            | Self::AttachmentNotFound { .. }
            | Self::AttachmentFailed { .. }
            | Self::TemplateFailed { .. }
            | Self::Rejected { .. } => FailureClass::Settled,
        }
    }
}

impl From<MailError> for AppErr {
    #[track_caller]
    fn from(error: MailError) -> Self {
        tracing::warn!(error = %error, code = error.code(), "mail operation failed");
        let status = call_failure_status(&error, error.http_status());
        AppErr::new(status, error.public_message())
            .with_code(error.code())
            .with_failure(&error)
    }
}
