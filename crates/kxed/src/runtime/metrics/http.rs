use super::write_family;
use kxed_fabric::Reject;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub(crate) struct HttpRequestAdmissionRejects {
    busy: AtomicU64,
    closed: AtomicU64,
}

impl HttpRequestAdmissionRejects {
    pub(crate) fn record(&self, reject: Reject) {
        let counter = match reject {
            Reject::Busy => &self.busy,
            _ => &self.closed,
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn render(&self, output: &mut String, name: &str, help: &str) {
        write_family(output, name, "counter", help);
        for (reason, value) in [
            ("busy", self.busy.load(Ordering::Relaxed)),
            ("closed", self.closed.load(Ordering::Relaxed)),
        ] {
            let _ = writeln!(output, "{name}{{reason=\"{reason}\"}} {value}");
        }
    }
}

/// HTTP handler 的 `Err` 由状态码表达、框架只按窗口抽样写日志，依赖故障期间的 5xx 比例只能从这里看到。
#[derive(Default)]
pub(crate) struct HttpResponseClasses(pub(crate) [AtomicU64; 5]);

impl HttpResponseClasses {
    pub(crate) fn render(&self, output: &mut String) {
        write_family(
            output,
            "kxed_http_responses_total",
            "counter",
            "HTTP responses by status class, including framework rejections after admission.",
        );
        for (index, counter) in self.0.iter().enumerate() {
            let value = counter.load(Ordering::Relaxed);
            let class = index + 1;
            let _ = writeln!(
                output,
                "kxed_http_responses_total{{class=\"{class}xx\"}} {value}"
            );
        }
    }
}

/// 响应产生前连接就被关闭的请求没有状态码可归类；依赖故障拖慢 handler、客户端或 LB 先放弃时，只有这里留痕。
#[derive(Default)]
pub(crate) struct HttpAbandonedRequests {
    pub(crate) client_gone: AtomicU64,
    pub(crate) shutdown_abort: AtomicU64,
}

impl HttpAbandonedRequests {
    pub(crate) fn render(&self, output: &mut String) {
        write_family(
            output,
            "kxed_http_requests_abandoned_total",
            "counter",
            "HTTP requests dropped before a response because the client left or shutdown cancelled the connection.",
        );
        for (reason, value) in [
            ("client_gone", self.client_gone.load(Ordering::Relaxed)),
            (
                "shutdown_abort",
                self.shutdown_abort.load(Ordering::Relaxed),
            ),
        ] {
            let _ = writeln!(
                output,
                "kxed_http_requests_abandoned_total{{reason=\"{reason}\"}} {value}"
            );
        }
    }
}

/// 504 表示 handler 可能已经执行；计数不区分路由，路由维度见耗时直方图的 5xx。
#[derive(Default)]
pub(crate) struct HttpHandlerTimeouts(pub(crate) AtomicU64);

impl HttpHandlerTimeouts {
    pub(crate) fn render(&self, output: &mut String) {
        write_family(
            output,
            "kxed_http_handler_timeout_total",
            "counter",
            "HTTP handlers that did not return response headers before server.http.handler_timeout.",
        );
        let _ = writeln!(
            output,
            "kxed_http_handler_timeout_total {}",
            self.0.load(Ordering::Relaxed)
        );
    }
}
