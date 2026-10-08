use super::{metric_label, write_family};
use axum::http::{Method, StatusCode};
use parking_lot::RwLock;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const BOUNDS: [f64; 13] = [
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0,
];
const BOUND_LABELS: [&str; 13] = [
    "0.005", "0.01", "0.025", "0.05", "0.1", "0.25", "0.5", "1", "2.5", "5", "10", "30", "60",
];
/// 不同 (method, route) 的上限；超过后归入 `route="overflow"`，路由模板来自应用代码，基数本应有界。
const MAX_SERIES: usize = 1_024;
const METHODS: [&str; 10] = [
    "GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "CONNECT", "TRACE", "other",
];
pub(crate) const UNMATCHED_ROUTE: &str = "unmatched";
const OVERFLOW_ROUTE: &str = "overflow";

#[derive(Default)]
struct ClassHistogram {
    buckets: [AtomicU64; BOUNDS.len()],
    sum_nanos: AtomicU64,
    count: AtomicU64,
}

impl ClassHistogram {
    fn observe(&self, elapsed: Duration) {
        let seconds = elapsed.as_secs_f64();
        if let Some(bucket) = BOUNDS.iter().position(|bound| seconds <= *bound) {
            self.buckets[bucket].fetch_add(1, Ordering::Relaxed);
        }
        let nanos = u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX);
        self.sum_nanos.fetch_add(nanos, Ordering::Relaxed);
        self.count.fetch_add(1, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct RouteHistogram([ClassHistogram; 5]);

/// 同一路由按 method 惰性分配，路由 key 用 `&str` 查找，热路径不分配。
#[derive(Default)]
struct RouteSeries([OnceLock<Box<RouteHistogram>>; METHODS.len()]);

#[derive(Default)]
struct Series {
    routes: HashMap<Box<str>, Arc<RouteSeries>>,
    pairs: usize,
}

/// HTTP 请求从准入到 handler 返回响应头的耗时，不含响应体传输。不经 metrics recorder，
/// 应用占用了全局 recorder 时同样输出。
#[derive(Default)]
pub(crate) struct HttpLatency {
    series: RwLock<Series>,
}

fn method_index(method: &Method) -> usize {
    METHODS
        .iter()
        .position(|name| *name == method.as_str())
        .unwrap_or(METHODS.len() - 1)
}

impl HttpLatency {
    pub(crate) fn record(
        &self,
        method: &Method,
        route: &str,
        status: StatusCode,
        elapsed: Duration,
    ) {
        let method = method_index(method);
        let class = usize::from(status.as_u16() / 100).clamp(1, 5) - 1;
        // 已登记的 (method, route) 在读锁内直接计数，不克隆 Arc。
        if let Some(histogram) = self
            .series
            .read()
            .routes
            .get(route)
            .and_then(|found| found.0[method].get())
        {
            histogram.0[class].observe(elapsed);
            return;
        }
        let series = self.series_for(method, route);
        series.0[method].get_or_init(Box::default).0[class].observe(elapsed);
    }

    #[cold]
    #[inline(never)]
    fn series_for(&self, method: usize, route: &str) -> Arc<RouteSeries> {
        let known = |series: &Series| {
            series
                .routes
                .get(route)
                .filter(|found| found.0[method].get().is_some())
                .cloned()
        };
        let mut series = self.series.write();
        if let Some(found) = known(&series) {
            return found;
        }
        let route = if series.pairs >= MAX_SERIES {
            OVERFLOW_ROUTE
        } else {
            series.pairs += 1;
            route
        };
        let found = series.routes.entry(route.into()).or_default().clone();
        found.0[method].get_or_init(Box::default);
        found
    }

    pub(crate) fn render(&self, output: &mut String) {
        let name = "kxed_http_request_duration_seconds";
        write_family(
            output,
            name,
            "histogram",
            "HTTP request time from admission until the handler returned response headers.",
        );
        let series = self.series.read();
        let mut routes = series.routes.iter().collect::<Vec<_>>();
        routes.sort_by(|left, right| left.0.cmp(right.0));
        let histograms = routes.into_iter().flat_map(|(route, by_method)| {
            let route = metric_label(route);
            by_method
                .0
                .iter()
                .zip(METHODS)
                .filter_map(move |(histogram, method)| {
                    Some((method, route.clone(), histogram.get()?))
                })
        });
        for (method, route, histogram) in histograms {
            for (index, class) in histogram.0.iter().enumerate() {
                let count = class.count.load(Ordering::Relaxed);
                if count == 0 {
                    continue;
                }
                let labels = format!(
                    "method=\"{method}\",route=\"{route}\",class=\"{}xx\"",
                    index + 1
                );
                let mut cumulative = 0;
                for (bucket, le) in class.buckets.iter().zip(BOUND_LABELS) {
                    cumulative += bucket.load(Ordering::Relaxed);
                    let _ = writeln!(output, "{name}_bucket{{{labels},le=\"{le}\"}} {cumulative}");
                }
                let _ = writeln!(output, "{name}_bucket{{{labels},le=\"+Inf\"}} {count}");
                let sum = class.sum_nanos.load(Ordering::Relaxed) as f64 / 1e9;
                let _ = writeln!(output, "{name}_sum{{{labels}}} {sum}");
                let _ = writeln!(output, "{name}_count{{{labels}}} {count}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rendered(latency: &HttpLatency) -> String {
        let mut output = String::new();
        latency.render(&mut output);
        output
    }

    #[test]
    fn nonstandard_methods_share_the_other_label() {
        let latency = HttpLatency::default();
        let custom = Method::from_bytes(b"PURGE").unwrap();
        latency.record(&custom, "/a", StatusCode::OK, Duration::from_millis(1));
        latency.record(&Method::GET, "/a", StatusCode::OK, Duration::from_millis(1));
        let output = rendered(&latency);
        assert!(output.contains(
            "kxed_http_request_duration_seconds_count{method=\"other\",route=\"/a\",class=\"2xx\"} 1"
        ));
        assert!(output.contains(
            "kxed_http_request_duration_seconds_count{method=\"GET\",route=\"/a\",class=\"2xx\"} 1"
        ));
    }

    #[test]
    fn routes_beyond_the_series_limit_fold_into_overflow() {
        let latency = HttpLatency::default();
        for index in 0..MAX_SERIES + 5 {
            let route = format!("/r{index}");
            latency.record(&Method::GET, &route, StatusCode::OK, Duration::ZERO);
        }
        latency.record(&Method::GET, "/r0", StatusCode::OK, Duration::ZERO);
        let output = rendered(&latency);
        assert!(output.contains(
            "kxed_http_request_duration_seconds_count{method=\"GET\",route=\"overflow\",class=\"2xx\"} 5"
        ));
        assert!(output.contains(
            "kxed_http_request_duration_seconds_count{method=\"GET\",route=\"/r0\",class=\"2xx\"} 2"
        ));
    }

    #[test]
    fn buckets_are_cumulative_and_end_at_the_count() {
        let latency = HttpLatency::default();
        latency.record(
            &Method::GET,
            "/s",
            StatusCode::OK,
            Duration::from_millis(300),
        );
        let output = rendered(&latency);
        let bucket = |le: &str| {
            format!(
                "kxed_http_request_duration_seconds_bucket{{method=\"GET\",route=\"/s\",class=\"2xx\",le=\"{le}\"}}"
            )
        };
        assert!(output.contains(&format!("{} 0", bucket("0.25"))));
        assert!(output.contains(&format!("{} 1", bucket("0.5"))));
        assert!(output.contains(&format!("{} 1", bucket("+Inf"))));
    }
}
