use crate::mail::MailError;
use std::time::Duration;

const SEND_TOTAL: &str = "kxed_mail_send_total";
const SEND_DURATION_SECONDS: &str = "kxed_mail_send_duration_seconds";
const ATTACHMENT_BYTES: &str = "kxed_mail_attachment_bytes";
const IN_FLIGHT: &str = "kxed_mail_in_flight";

/// 将发信错误映射为 Prometheus `outcome` 标签取值。
pub(crate) fn error_outcome(error: &MailError) -> &'static str {
    match error {
        MailError::InvalidRequest { .. } => "invalid",
        MailError::AttachmentNotFound { .. }
        | MailError::AttachmentUnavailable { .. }
        | MailError::AttachmentFailed { .. } => "attachment_failed",
        MailError::TemplateFailed { .. } => "template_failed",
        MailError::DeadlineExceeded | MailError::Timeout { .. } => "timeout",
        MailError::Unavailable { .. } | MailError::Transient { .. } => "transient",
        MailError::Interrupted { .. } => "interrupted",
        MailError::Rejected { .. } => "rejected",
    }
}

/// 将收信（IMAP / POP3）错误映射为 Prometheus `outcome` 标签取值。
#[cfg(any(feature = "mail-imap", feature = "mail-pop3"))]
pub(crate) fn inbound_error_outcome(error: &MailError, fallback: &'static str) -> &'static str {
    match error {
        MailError::InvalidRequest { .. } => "invalid",
        MailError::DeadlineExceeded | MailError::Timeout { .. } => "timeout",
        MailError::Unavailable { .. } | MailError::Transient { .. } => "transient",
        MailError::Interrupted { .. } => "interrupted",
        MailError::Rejected { .. } => "rejected",
        _ => fallback,
    }
}

/// 跟踪单次发信在途计数并在结束时记录耗时与结局指标。
pub(crate) struct SendMetricGuard {
    finished: bool,
}

impl SendMetricGuard {
    pub(crate) fn start() -> Self {
        metrics::gauge!(IN_FLIGHT).increment(1.0);
        Self { finished: false }
    }

    pub(crate) fn finish(
        mut self,
        outcome: &'static str,
        elapsed: Duration,
        attachment_bytes: usize,
    ) {
        self.finished = true;
        metrics::gauge!(IN_FLIGHT).decrement(1.0);
        metrics::counter!(SEND_TOTAL, "outcome" => outcome).increment(1);
        metrics::histogram!(SEND_DURATION_SECONDS).record(elapsed.as_secs_f64());
        if attachment_bytes > 0 {
            metrics::histogram!(ATTACHMENT_BYTES).record(attachment_bytes as f64);
        }
    }
}

impl Drop for SendMetricGuard {
    fn drop(&mut self) {
        if !self.finished {
            metrics::gauge!(IN_FLIGHT).decrement(1.0);
            metrics::counter!(SEND_TOTAL, "outcome" => "cancelled").increment(1);
        }
    }
}
