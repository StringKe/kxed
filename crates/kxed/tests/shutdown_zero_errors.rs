#![cfg(feature = "livecell")]

use kxed::axum::body::Body;
use kxed::axum::http::StatusCode;
use kxed::axum::response::Response;
use kxed::axum::routing::get;
use kxed::config::ConfigLoader;
use kxed::plugin::{Plugin, PluginResult, PluginRun, PluginStop};
use kxed::plugins::livecell::{
    LiveComponent, LiveResult, LivecellPlugin, MountCtx, RenderCtx, RenderSsr, Viewer,
};
use kxed::prelude::*;
use kxed::task::{NormalTask, TaskCtx, TaskMode, TaskSpec};
use kxed::testing::EVENT_LIMIT;
use serde::{Deserialize, Serialize};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{Mutex as AsyncMutex, Notify};

/// 活跃 SSE 与挂起流在 150ms 的 http_drain 下停机须在此窗口内返回。
const SHUTDOWN_BUDGET: Duration = Duration::from_secs(5);
/// 任务忽略取消时停机仍须在此窗口内返回，超出即视为停机被卡住。
const STUBBORN_SHUTDOWN_BUDGET: Duration = Duration::from_secs(12);

#[derive(Clone, Default)]
struct LogBuffer(Arc<Mutex<Vec<u8>>>);

impl LogBuffer {
    fn clear(&self) {
        self.0.lock().expect("log lock").clear();
    }

    fn take_json_lines(&self) -> Vec<serde_json::Value> {
        let raw = {
            let mut guard = self.0.lock().expect("log lock");
            std::mem::take(&mut *guard)
        };
        String::from_utf8_lossy(&raw)
            .lines()
            .filter(|line| !line.trim().is_empty())
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .collect()
    }
}

struct BufWriter(Arc<Mutex<Vec<u8>>>);

impl io::Write for BufWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().expect("log lock").extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogBuffer {
    type Writer = BufWriter;

    fn make_writer(&'a self) -> Self::Writer {
        BufWriter(Arc::clone(&self.0))
    }
}

static LOG_BUFFER: OnceLock<LogBuffer> = OnceLock::new();
static TEST_SERIAL: OnceLock<AsyncMutex<()>> = OnceLock::new();

fn init_capture() -> (&'static LogBuffer, &'static AsyncMutex<()>) {
    let buffer = LOG_BUFFER.get_or_init(|| {
        let buf = LogBuffer::default();
        let subscriber = tracing_subscriber::fmt()
            .json()
            .with_env_filter(
                "info,kxed=debug,kxed_runtime=debug,kxed_plugins=debug,kxed_core=debug",
            )
            .with_writer(buf.clone())
            .finish();
        let _ = tracing::subscriber::set_global_default(subscriber);
        buf
    });
    let lock = TEST_SERIAL.get_or_init(|| AsyncMutex::new(()));
    (buffer, lock)
}

fn assert_zero_shutdown_errors(buffer: &LogBuffer, context: &str) {
    let lines = buffer.take_json_lines();
    let errors: Vec<_> = lines
        .into_iter()
        .filter(|entry| {
            entry
                .get("level")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|level| level.eq_ignore_ascii_case("ERROR"))
        })
        .collect();
    assert!(
        errors.is_empty(),
        "{context}: expected level=ERROR count == 0 during shutdown window, got {}: {errors:#?}",
        errors.len()
    );
}

struct DrainCheckPage;

impl LiveComponent for DrainCheckPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        ctx.subscribe("topic:zero-err");
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        "zero-err"
    }
}

async fn read_until(stream: &mut tokio::net::TcpStream, needle: &str) -> String {
    let mut buf = Vec::new();
    let mut tmp = [0_u8; 1024];
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let n = stream.read(&mut tmp).await.expect("read stream");
            assert!(n > 0, "unexpected EOF waiting for {needle:?}");
            buf.extend_from_slice(&tmp[..n]);
            let text = String::from_utf8_lossy(&buf);
            if text.contains(needle) {
                return text.into_owned();
            }
        }
    })
    .await
    .expect("timeout reading initial stream")
}

fn base_config() -> ConfigLoader {
    ConfigLoader::testing()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.shutdown.drain_delay", "0s")
        .unwrap()
        .with_override("server.shutdown.http_drain", "150ms")
        .unwrap()
        .with_override("server.shutdown.connection_drain", "150ms")
        .unwrap()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
}

#[derive(Default)]
struct SlowTaskProbe {
    started: AtomicBool,
    started_notify: Notify,
}

struct SlowTaskProbeHandle(Arc<SlowTaskProbe>);

#[derive(Clone, Serialize, Deserialize)]
struct StubbornSlowTask;

impl TaskSpec for StubbornSlowTask {
    type Output = ();
    type Error = AppErr;
    const KEY: u64 = 44_992;
    const NAME: &'static str = "test.shutdown.stubborn-slow";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for StubbornSlowTask {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let probe = &ctx.require_state::<SlowTaskProbeHandle>()?.0;
        probe.started.store(true, Ordering::Release);
        probe.started_notify.notify_waiters();
        // 故意不提前退出，测试超出 task drain 窗口被取消后停机是否记 WARN 而零 ERROR。
        tokio::time::sleep(Duration::from_secs(30)).await;
        Ok(())
    }
}

struct CustomAsyncCleanupPlugin {
    cleaned: Arc<AtomicBool>,
}

impl Plugin for CustomAsyncCleanupPlugin {
    async fn start(&mut self, _ctx: PluginRun) -> PluginResult {
        Ok(())
    }

    async fn drain(&mut self, _ctx: PluginStop) -> PluginResult {
        tokio::time::sleep(Duration::from_millis(80)).await;
        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        tokio::time::sleep(Duration::from_millis(50)).await;
        self.cleaned.store(true, Ordering::Release);
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_and_livecell_sse_shutdown_emits_zero_errors() {
    let (buffer, lock) = init_capture();
    let _guard = lock.lock().await;
    buffer.clear();

    let livecell = LivecellPlugin::new()
        .page("/zero-err", || DrainCheckPage)
        .expect("register page");
    let runtime = livecell.runtime();

    // 挂一条持续等待的流式响应路由，在 shutdown 时触发 http_drain 切片取消。
    let axum = kxed::axum::Router::new().route(
        "/hang-stream",
        get(|| async {
            let stream =
                futures_util::stream::pending::<Result<kxed::axum::body::Bytes, io::Error>>();
            Response::builder()
                .status(StatusCode::OK)
                .body(Body::from_stream(stream))
                .unwrap()
        }),
    );

    let running = App::new()
        .without_logging()
        .config(
            base_config()
                .with_override("livecell.forward.enabled", false)
                .unwrap(),
        )
        .axum_router(axum)
        .plugin(livecell)
        .start()
        .await
        .expect("start app");

    let addr = running.http_addr();
    let mounted = runtime
        .mount("/zero-err", None, Viewer::anonymous())
        .await
        .expect("mount page");

    let mut sse_client = tokio::net::TcpStream::connect(addr).await.unwrap();
    let sse_req = format!(
        "GET /_livecell/stream HTTP/1.1\r\nHost: {addr}\r\nConnection: keep-alive\r\nX-Livecell-Page: {}\r\nX-Livecell-Connection: {}\r\nX-Livecell-CSRF: {}\r\nX-Livecell-Revision: {}\r\n\r\n",
        mounted.page, mounted.connection, mounted.csrf, mounted.revision
    );
    sse_client.write_all(sse_req.as_bytes()).await.unwrap();
    let _ = read_until(&mut sse_client, &mounted.page).await;

    let mut hang_client = tokio::net::TcpStream::connect(addr).await.unwrap();
    let hang_req = format!("GET /hang-stream HTTP/1.1\r\nHost: {addr}\r\n\r\n");
    hang_client.write_all(hang_req.as_bytes()).await.unwrap();
    let _ = read_until(&mut hang_client, "200 OK").await;

    buffer.clear();
    tokio::time::timeout(SHUTDOWN_BUDGET, running.shutdown())
        .await
        .expect("shutdown completes promptly")
        .expect("http/sse shutdown must return Ok");

    assert_zero_shutdown_errors(buffer, "http_and_livecell_sse_shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stubborn_task_drain_and_multi_plugin_shutdown_emit_zero_errors() {
    let (buffer, lock) = init_capture();
    let _guard = lock.lock().await;
    buffer.clear();

    let probe = Arc::new(SlowTaskProbe::default());
    let cleaned = Arc::new(AtomicBool::new(false));
    let running = App::new()
        .without_logging()
        .config(base_config())
        .provide(SlowTaskProbeHandle(probe.clone()))
        .plugin(CustomAsyncCleanupPlugin {
            cleaned: cleaned.clone(),
        })
        .start()
        .await
        .expect("start app");

    let service = running.app().tasks().expect("task service");
    service
        .register_normal::<StubbornSlowTask>()
        .expect("register slow task");
    let _handle = running
        .app()
        .submit(StubbornSlowTask)
        .await
        .expect("submit slow task");

    tokio::time::timeout(EVENT_LIMIT, async {
        while !probe.started.load(Ordering::Acquire) {
            probe.started_notify.notified().await;
        }
    })
    .await
    .expect("slow task started");

    buffer.clear();
    tokio::time::timeout(STUBBORN_SHUTDOWN_BUDGET, running.shutdown())
        .await
        .expect("shutdown completes within budget")
        .expect("task drain timeout shutdown must return Ok");

    assert!(cleaned.load(Ordering::Acquire), "custom plugin cleanup ran");
    assert_zero_shutdown_errors(buffer, "stubborn_task_drain_and_multi_plugin_shutdown");
}
