use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

const SERIES: [(&str, &str); 5] = [
    ("http", "write"),
    ("websocket", "write"),
    ("tcp", "write"),
    ("websocket", "drain"),
    ("tcp", "drain"),
];

static TIMEOUTS: [AtomicU64; 5] = [
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
];

fn counter(protocol: &str, lifecycle: &str) -> &'static AtomicU64 {
    let index = SERIES
        .iter()
        .position(|series| *series == (protocol, lifecycle))
        .expect("write timeout series is registered");
    &TIMEOUTS[index]
}

pub(crate) fn record_write_timeout(protocol: &'static str, lifecycle: &'static str) {
    counter(protocol, lifecycle).fetch_add(1, Ordering::Relaxed);
}

#[cfg(test)]
pub(crate) fn write_timeouts(protocol: &str, lifecycle: &str) -> u64 {
    counter(protocol, lifecycle).load(Ordering::Relaxed)
}

pub(crate) fn render_write_timeout_metrics(output: &mut String) {
    let _ = writeln!(
        output,
        "# HELP kxed_connection_write_timeout_total Writes that made no progress before the write deadline, by protocol and lifecycle."
    );
    let _ = writeln!(output, "# TYPE kxed_connection_write_timeout_total counter");
    for ((protocol, lifecycle), value) in SERIES.iter().zip(&TIMEOUTS) {
        let _ = writeln!(
            output,
            "kxed_connection_write_timeout_total{{protocol=\"{protocol}\",lifecycle=\"{lifecycle}\"}} {}",
            value.load(Ordering::Relaxed)
        );
    }
}
