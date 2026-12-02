use crate::mail::MailError;
use std::time::Duration;

const OPS_TOTAL: &str = "kxed_mail_pop3_ops_total";
const OP_DURATION_SECONDS: &str = "kxed_mail_pop3_op_duration_seconds";
const MESSAGE_BYTES: &str = "kxed_mail_pop3_message_bytes";
const IN_FLIGHT: &str = "kxed_mail_pop3_in_flight";

/// 将 POP3 错误映射为 Prometheus `outcome` 标签取值。
pub(crate) fn error_outcome(error: &MailError) -> &'static str {
    match error {
        MailError::InvalidRequest { .. } => "invalid",
        MailError::DeadlineExceeded | MailError::Timeout { .. } => "timeout",
        MailError::Unavailable { .. } | MailError::Transient { .. } => "transient",
        MailError::Interrupted { .. } => "interrupted",
        MailError::Rejected { .. } => "rejected",
        _ => "failed",
    }
}

/// 跟踪单次 POP3 操作在途计数并在结束时记录耗时与结局指标。
pub(crate) struct Pop3MetricGuard {
    op: &'static str,
    finished: bool,
}

impl Pop3MetricGuard {
    pub(crate) fn start(op: &'static str) -> Self {
        metrics::gauge!(IN_FLIGHT).increment(1.0);
        Self {
            op,
            finished: false,
        }
    }

    pub(crate) fn finish(mut self, outcome: &'static str, elapsed: Duration, message_bytes: usize) {
        self.finished = true;
        metrics::gauge!(IN_FLIGHT).decrement(1.0);
        metrics::counter!(OPS_TOTAL, "op" => self.op, "outcome" => outcome).increment(1);
        metrics::histogram!(OP_DURATION_SECONDS, "op" => self.op).record(elapsed.as_secs_f64());
        if message_bytes > 0 {
            metrics::histogram!(MESSAGE_BYTES).record(message_bytes as f64);
        }
    }
}

impl Drop for Pop3MetricGuard {
    fn drop(&mut self) {
        if !self.finished {
            metrics::gauge!(IN_FLIGHT).decrement(1.0);
            metrics::counter!(OPS_TOTAL, "op" => self.op, "outcome" => "cancelled").increment(1);
        }
    }
}
