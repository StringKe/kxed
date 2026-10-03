use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadTimeout {
    FirstFrame,
    ReadIdle,
}

impl ReadTimeout {
    const fn label(self) -> &'static str {
        match self {
            Self::FirstFrame => "first_frame",
            Self::ReadIdle => "read_idle",
        }
    }
}

const SERIES: [(&str, ReadTimeout); 3] = [
    ("tcp", ReadTimeout::FirstFrame),
    ("tcp", ReadTimeout::ReadIdle),
    ("websocket", ReadTimeout::ReadIdle),
];

static TIMEOUTS: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];

fn counter(protocol: &str, reason: ReadTimeout) -> &'static AtomicU64 {
    let index = SERIES
        .iter()
        .position(|series| *series == (protocol, reason))
        .expect("read timeout series is registered");
    &TIMEOUTS[index]
}

/// 对端静默是常态（客户端休眠、网络切换），只记 debug 与计数，不按连接写 warn。
pub(crate) fn record_read_timeout(
    protocol: &'static str,
    reason: ReadTimeout,
    request_id: Option<&str>,
) {
    counter(protocol, reason).fetch_add(1, Ordering::Relaxed);
    tracing::debug!(
        category = "io",
        status = "timeout",
        protocol,
        reason = reason.label(),
        request_id,
        "connection closed after the peer stayed silent past the read deadline"
    );
}

pub(crate) fn render_read_timeout_metrics(output: &mut String) {
    let _ = writeln!(
        output,
        "# HELP kxed_connection_read_timeout_total Connections closed because the peer sent nothing before the first-frame or read-idle deadline."
    );
    let _ = writeln!(output, "# TYPE kxed_connection_read_timeout_total counter");
    for ((protocol, reason), value) in SERIES.iter().zip(&TIMEOUTS) {
        let _ = writeln!(
            output,
            "kxed_connection_read_timeout_total{{protocol=\"{protocol}\",reason=\"{}\"}} {}",
            reason.label(),
            value.load(Ordering::Relaxed)
        );
    }
}
