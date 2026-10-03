use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy)]
pub(crate) enum UdpDropReason {
    NotAccepting,
    TooLarge,
    HandlerCapacity,
}

/// 入站数据报的丢弃原因计数与在途 handler 数，口径与 `kxed_udp_binding_admission_reject_total` 一致。
#[derive(Default)]
pub(crate) struct UdpInboundStats {
    not_accepting: AtomicU64,
    too_large: AtomicU64,
    handler_capacity: AtomicU64,
    in_flight: AtomicU64,
}

impl UdpInboundStats {
    pub(crate) fn record_drop(&self, reason: UdpDropReason) {
        let counter = match reason {
            UdpDropReason::NotAccepting => &self.not_accepting,
            UdpDropReason::TooLarge => &self.too_large,
            UdpDropReason::HandlerCapacity => &self.handler_capacity,
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn set_in_flight(&self, value: usize) {
        self.in_flight.store(value as u64, Ordering::Relaxed);
    }

    pub(crate) fn render(&self, output: &mut String) {
        let _ = writeln!(
            output,
            "# HELP kxed_udp_drop_total Inbound datagrams dropped before a handler ran, by reason."
        );
        let _ = writeln!(output, "# TYPE kxed_udp_drop_total counter");
        for (reason, counter) in [
            ("not_accepting", &self.not_accepting),
            ("too_large", &self.too_large),
            ("handler_capacity", &self.handler_capacity),
        ] {
            let _ = writeln!(
                output,
                "kxed_udp_drop_total{{reason=\"{reason}\"}} {}",
                counter.load(Ordering::Relaxed)
            );
        }
        let _ = writeln!(
            output,
            "# HELP kxed_udp_handlers_in_flight Datagram handlers currently running."
        );
        let _ = writeln!(output, "# TYPE kxed_udp_handlers_in_flight gauge");
        let _ = writeln!(
            output,
            "kxed_udp_handlers_in_flight {}",
            self.in_flight.load(Ordering::Relaxed)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_are_rendered_per_reason_with_in_flight_gauge() {
        let stats = UdpInboundStats::default();
        stats.record_drop(UdpDropReason::TooLarge);
        stats.record_drop(UdpDropReason::HandlerCapacity);
        stats.record_drop(UdpDropReason::HandlerCapacity);
        stats.set_in_flight(5);
        let mut output = String::new();
        stats.render(&mut output);
        assert!(output.contains("kxed_udp_drop_total{reason=\"not_accepting\"} 0\n"));
        assert!(output.contains("kxed_udp_drop_total{reason=\"too_large\"} 1\n"));
        assert!(output.contains("kxed_udp_drop_total{reason=\"handler_capacity\"} 2\n"));
        assert!(output.contains("kxed_udp_handlers_in_flight 5\n"));
    }
}
