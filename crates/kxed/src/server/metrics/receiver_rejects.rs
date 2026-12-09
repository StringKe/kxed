use super::write_family;
use kxed_runtime::fabric::Reject;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub(crate) struct ReceiverRejectMetrics {
    pub(crate) busy: AtomicU64,
    pub(crate) closed: AtomicU64,
    pub(crate) no_route: AtomicU64,
    pub(crate) peer_dead: AtomicU64,
    pub(crate) too_large: AtomicU64,
    pub(crate) encode: AtomicU64,
}

impl ReceiverRejectMetrics {
    pub(crate) fn record(&self, reject: Reject) {
        let counter = match reject {
            Reject::Busy => &self.busy,
            Reject::Closed => &self.closed,
            Reject::PeerDead => &self.peer_dead,
            Reject::NoRoute => &self.no_route,
            Reject::TooLarge => &self.too_large,
            Reject::Encode => &self.encode,
            _ => &self.closed,
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn render(&self, output: &mut String, name: &str, help: &str) {
        write_family(output, name, "counter", help);
        for (reason, value) in [
            ("busy", self.busy.load(Ordering::Relaxed)),
            ("closed", self.closed.load(Ordering::Relaxed)),
            ("no_route", self.no_route.load(Ordering::Relaxed)),
            ("peer_dead", self.peer_dead.load(Ordering::Relaxed)),
            ("too_large", self.too_large.load(Ordering::Relaxed)),
            ("encode", self.encode.load(Ordering::Relaxed)),
        ] {
            let _ = writeln!(output, "{name}{{reason=\"{reason}\"}} {value}");
        }
    }
}
