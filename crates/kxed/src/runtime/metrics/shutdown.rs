use super::write_family;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShutdownSurface {
    Http,
    Ws,
    Tcp,
    Udp,
}

const SURFACES: [(ShutdownSurface, &str); 4] = [
    (ShutdownSurface::Http, "http"),
    (ShutdownSurface::Ws, "ws"),
    (ShutdownSurface::Tcp, "tcp"),
    (ShutdownSurface::Udp, "udp"),
];

/// 停机期间流量损失的三种去向：被拒（客户端可重试）、被截断（在途工作丢失）、被要求重连（1012 或 FIN）。
#[derive(Default)]
pub(crate) struct ShutdownMetrics {
    rejected: [AtomicU64; 4],
    cancelled: [AtomicU64; 4],
    redirected: [AtomicU64; 4],
}

impl ShutdownMetrics {
    pub(crate) fn rejected(&self, surface: ShutdownSurface) {
        self.rejected[surface as usize].fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn cancelled(&self, surface: ShutdownSurface) {
        self.cancelled[surface as usize].fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn redirected(&self, surface: ShutdownSurface) {
        self.redirected[surface as usize].fetch_add(1, Ordering::Relaxed);
    }

    /// 停机中结束的连接都带重连信号；`cut` 表示 handler 没在窗口内返回、被强制截断。
    pub(crate) fn connection_closed(&self, surface: ShutdownSurface, stopping: bool, cut: bool) {
        if stopping {
            self.redirected(surface);
            if cut {
                self.cancelled(surface);
            }
        }
    }

    pub(crate) fn render(&self, output: &mut String) {
        for (name, help, counters) in [
            (
                "kxed_shutdown_reject_total",
                "New requests, connections and datagrams refused while this process shuts down, by surface.",
                &self.rejected,
            ),
            (
                "kxed_shutdown_cancel_total",
                "In-flight requests, handlers and connections cut when the shutdown window elapsed, by surface.",
                &self.cancelled,
            ),
            (
                "kxed_shutdown_redirect_total",
                "Connections closed during shutdown with a reconnect signal (WebSocket 1012, TCP FIN), by surface.",
                &self.redirected,
            ),
        ] {
            write_family(output, name, "counter", help);
            for (surface, label) in SURFACES {
                let value = counters[surface as usize].load(Ordering::Relaxed);
                let _ = writeln!(output, "{name}{{surface=\"{label}\"}} {value}");
            }
        }
    }
}
