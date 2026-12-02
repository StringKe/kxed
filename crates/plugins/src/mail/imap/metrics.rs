use crate::mail::MailError;
use std::time::{Duration, Instant};

const OPERATIONS_TOTAL: &str = "kxed_mail_imap_operations_total";
const OPERATION_DURATION_SECONDS: &str = "kxed_mail_imap_operation_duration_seconds";
const MESSAGES_TOTAL: &str = "kxed_mail_imap_messages_total";
const IN_FLIGHT: &str = "kxed_mail_imap_in_flight";

pub(crate) fn error_outcome(error: &MailError) -> &'static str {
    match error {
        MailError::InvalidRequest { .. } => "invalid",
        MailError::DeadlineExceeded | MailError::Timeout { .. } => "timeout",
        MailError::Unavailable { .. } | MailError::Transient { .. } => "transient",
        MailError::Interrupted { .. } => "interrupted",
        MailError::Rejected { .. } => "rejected",
        _ => "error",
    }
}

pub(crate) fn record_fetched_messages(count: usize) {
    if count > 0 {
        metrics::counter!(MESSAGES_TOTAL).increment(count as u64);
    }
}

/// 跟踪单次 IMAP 操作的在途计数、耗时与结局指标。
pub(crate) struct ImapOpMetricGuard {
    op: &'static str,
    started: Instant,
    finished: bool,
}

impl ImapOpMetricGuard {
    pub(crate) fn start(op: &'static str) -> Self {
        metrics::gauge!(IN_FLIGHT).increment(1.0);
        Self {
            op,
            started: Instant::now(),
            finished: false,
        }
    }

    pub(crate) fn finish_result<T>(self, result: Result<T, MailError>) -> Result<T, MailError> {
        match &result {
            Ok(_) => self.finish("ok"),
            Err(err) => self.finish(error_outcome(err)),
        }
        result
    }

    pub(crate) fn finish_err(self, error: &MailError) {
        self.finish(error_outcome(error));
    }

    fn finish(mut self, outcome: &'static str) {
        let elapsed: Duration = self.started.elapsed();
        self.finished = true;
        metrics::gauge!(IN_FLIGHT).decrement(1.0);
        metrics::counter!(OPERATIONS_TOTAL, "op" => self.op, "outcome" => outcome).increment(1);
        metrics::histogram!(OPERATION_DURATION_SECONDS, "op" => self.op)
            .record(elapsed.as_secs_f64());
    }
}

impl Drop for ImapOpMetricGuard {
    fn drop(&mut self) {
        if !self.finished {
            metrics::gauge!(IN_FLIGHT).decrement(1.0);
            metrics::counter!(OPERATIONS_TOTAL, "op" => self.op, "outcome" => "cancelled")
                .increment(1);
        }
    }
}
