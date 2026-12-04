//! `telemetry.metrics.enabled` 时按 `telemetry.metrics.interval` 把 `/metrics` 同一份文本转成 OTLP 推到 `/v1/metrics`。
//! 手写渲染的 `kxed_*` 与应用 `metrics::` 埋点只存在于这份文本里，OTel Meter 读不到，所以从文本转换。

mod exposition;
mod otlp;
#[cfg(test)]
mod tests;

use super::config::{OtlpProtocol, TelemetrySettings};
use crate::log_window::LogWindow;
use crate::runtime::Runtime;
use arc_swap::ArcSwapOption;
use kxed_core::ExposeSecret;
use prost::Message as _;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SCOPE: &str = "kxed";
/// 后端持续不可达时每分钟一条 warn，其余计入下一条的 `suppressed`。
static FAILURE_LOG: LogWindow = LogWindow::new(Duration::from_secs(60));
static SOURCE: ArcSwapOption<Source> = ArcSwapOption::const_empty();

/// 只持弱引用：runtime 停机释放后导出跳过，桥接不延长它的生命周期。
struct Source(Weak<Runtime>);

/// App 启动后登记本进程的 runtime；同一进程先后运行多个 App 时以最后启动的为准。
pub(crate) fn publish(runtime: &Arc<Runtime>) {
    SOURCE.store(Some(Arc::new(Source(Arc::downgrade(runtime)))));
}

/// 导出线程；drop 时再导出一次再退出，最多阻塞一个 `telemetry.otlp.timeout`，随 `Providers` 活到 `main` 结束。
pub(crate) struct MetricsBridge {
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl MetricsBridge {
    pub(crate) fn start(
        settings: &TelemetrySettings,
        interval: Duration,
        service_namespace: Option<String>,
    ) -> Result<Self, String> {
        let target = Target::new(settings, service_namespace);
        let (stop, stopped) = mpsc::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("kxed-otlp-metrics".to_owned())
            .spawn(move || {
                // blocking client 自带运行时，不能在 tokio 的线程上建出或丢弃，所以在本线程里建。
                let client = match target.client() {
                    Ok(client) => client,
                    Err(error) => return failed(&error),
                };
                loop {
                    let last = !matches!(
                        stopped.recv_timeout(interval),
                        Err(RecvTimeoutError::Timeout)
                    );
                    target.export(&client);
                    if last {
                        break;
                    }
                }
            })
            .map_err(|error| format!("OTLP metric bridge cannot start: {error}"))?;
        Ok(Self {
            stop: Some(stop),
            thread: Some(thread),
        })
    }
}

impl Drop for MetricsBridge {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Target {
    url: String,
    protocol: OtlpProtocol,
    timeout: Duration,
    headers: Vec<(String, String)>,
    service_name: String,
    service_instance_id: String,
    service_namespace: Option<String>,
    start_unix_nano: u64,
}

impl Target {
    fn new(settings: &TelemetrySettings, service_namespace: Option<String>) -> Self {
        Self {
            url: format!("{}/v1/metrics", settings.endpoint),
            protocol: settings.protocol,
            timeout: settings.timeout,
            headers: settings
                .headers
                .iter()
                .map(|(name, value)| (name.clone(), value.expose_secret().to_owned()))
                .collect(),
            service_name: settings.service_name.clone(),
            service_instance_id: settings.service_instance_id.clone(),
            service_namespace,
            start_unix_nano: unix_nanos(),
        }
    }

    fn client(&self) -> Result<reqwest::blocking::Client, String> {
        reqwest::blocking::Client::builder()
            .timeout(self.timeout)
            .build()
            .map_err(|error| error.to_string())
    }

    /// 读不到 runtime（还没启动或已经停机）时这一轮不导出。
    fn export(&self, client: &reqwest::blocking::Client) {
        let Some(runtime) = SOURCE.load_full().and_then(|source| source.0.upgrade()) else {
            return;
        };
        let text = runtime.render_metrics();
        drop(runtime);
        let families = exposition::parse(&text);
        let clock = otlp::Clock {
            start_unix_nano: self.start_unix_nano,
            now_unix_nano: unix_nanos(),
        };
        let request = otlp::request(
            &self.service_name,
            &self.service_instance_id,
            self.service_namespace.as_deref(),
            SCOPE,
            &families,
            clock,
        );
        let (body, content_type) = match self.protocol {
            OtlpProtocol::HttpProtobuf => (request.encode_to_vec(), "application/x-protobuf"),
            OtlpProtocol::HttpJson => match serde_json::to_vec(&request) {
                Ok(body) => (body, "application/json"),
                Err(error) => return failed(&error.to_string()),
            },
        };
        let mut post = client
            .post(&self.url)
            .header(reqwest::header::CONTENT_TYPE, content_type);
        for (name, value) in &self.headers {
            post = post.header(name, value);
        }
        if let Err(error) = post
            .body(body)
            .send()
            .and_then(|response| response.error_for_status())
        {
            failed(&error.without_url().to_string());
        }
    }
}

/// 错误不带 URL 与请求头：endpoint 可能含凭据，请求头是 secret。
fn failed(error: &str) {
    if let Some(suppressed) = FAILURE_LOG.admit(Instant::now()) {
        tracing::warn!(%error, suppressed, "OTLP metric export failed; /metrics is unaffected");
    }
}

fn unix_nanos() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX)
        })
}
