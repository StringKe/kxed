//! 可选进程级 panic hook：panic 线程仅捕获栈帧快速入队，后台专用线程符号化截断并触发上报。

use std::backtrace::Backtrace;
use std::panic::PanicHookInfo;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::thread;
use std::time::Duration;

const DEFAULT_QUEUE_CAPACITY: usize = 64;
const DEFAULT_MAX_STACK_BYTES: usize = 8192;
const DEFAULT_MAIN_FLUSH_TIMEOUT: Duration = Duration::from_secs(2);

/// 后台线程完成符号化与截断后的 panic 报告。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanicReport {
    pub message: String,
    pub location: Option<String>,
    pub thread: String,
    pub is_main_thread: bool,
    pub backtrace: String,
    pub dropped_before: u64,
}

/// 进程级后台符号化 panic hook 配置。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanicHookOptions {
    pub queue_capacity: usize,
    pub max_stack_bytes: usize,
    pub main_thread_flush_timeout: Duration,
    pub chain_previous: bool,
}

impl Default for PanicHookOptions {
    fn default() -> Self {
        Self {
            queue_capacity: DEFAULT_QUEUE_CAPACITY,
            max_stack_bytes: DEFAULT_MAX_STACK_BYTES,
            main_thread_flush_timeout: DEFAULT_MAIN_FLUSH_TIMEOUT,
            chain_previous: true,
        }
    }
}

impl PanicHookOptions {
    #[must_use]
    pub fn with_queue_capacity(mut self, capacity: usize) -> Self {
        self.queue_capacity = capacity.max(1);
        self
    }
    #[must_use]
    pub fn with_max_stack_bytes(mut self, max_bytes: usize) -> Self {
        self.max_stack_bytes = max_bytes;
        self
    }
    #[must_use]
    pub fn with_main_thread_flush_timeout(mut self, timeout: Duration) -> Self {
        self.main_thread_flush_timeout = timeout;
        self
    }
    #[must_use]
    pub fn with_chain_previous(mut self, chain: bool) -> Self {
        self.chain_previous = chain;
        self
    }
}

struct RawPanic {
    message: String,
    location: Option<String>,
    thread: String,
    is_main_thread: bool,
    backtrace: Backtrace,
}

enum PanicCommand {
    Report(RawPanic),
    Flush(mpsc::SyncSender<()>),
}

#[derive(Clone)]
struct PanicDispatcher {
    sender: SyncSender<PanicCommand>,
    dropped: Arc<AtomicU64>,
    dropped_total: Arc<AtomicU64>,
}

impl PanicDispatcher {
    fn spawn<F>(options: &PanicHookOptions, reporter: F) -> Self
    where
        F: Fn(&PanicReport) + Send + 'static,
    {
        let capacity = options.queue_capacity.max(1);
        let max_stack_bytes = options.max_stack_bytes;
        let (sender, receiver) = mpsc::sync_channel::<PanicCommand>(capacity);
        let dropped = Arc::new(AtomicU64::new(0));
        let dropped_total = Arc::new(AtomicU64::new(0));
        let worker_dropped = Arc::clone(&dropped);

        let _ = thread::Builder::new()
            .name("kxed-panic-reporter".to_owned())
            .spawn(move || {
                while let Ok(command) = receiver.recv() {
                    match command {
                        PanicCommand::Report(raw) => {
                            let report = PanicReport {
                                message: raw.message,
                                location: raw.location,
                                thread: raw.thread,
                                is_main_thread: raw.is_main_thread,
                                backtrace: truncate_utf8(
                                    raw.backtrace.to_string(),
                                    max_stack_bytes,
                                ),
                                dropped_before: worker_dropped.swap(0, Ordering::Relaxed),
                            };
                            reporter(&report);
                        }
                        PanicCommand::Flush(done) => {
                            let _ = done.try_send(());
                        }
                    }
                }
            });

        Self {
            sender,
            dropped,
            dropped_total,
        }
    }

    fn enqueue(&self, raw: RawPanic) -> bool {
        match self.sender.try_send(PanicCommand::Report(raw)) {
            Ok(()) => true,
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                self.dropped_total.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    fn flush(&self, timeout: Duration) -> bool {
        if timeout.is_zero() {
            return false;
        }
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        if self.sender.send(PanicCommand::Flush(done_tx)).is_err() {
            return false;
        }
        done_rx.recv_timeout(timeout).is_ok()
    }

    fn dropped_total(&self) -> u64 {
        self.dropped_total.load(Ordering::Relaxed)
    }
}

/// 后台 panic 报告句柄：可等待已入队的报告处理完，可读取队列满丢弃计数。
pub struct PanicHookGuard {
    dispatcher: PanicDispatcher,
    drop_flush_timeout: Duration,
}

impl PanicHookGuard {
    /// 等待后台线程处理完之前已入队的 panic 报告；在超时内完成返回 `true`。
    pub fn wait_flush(&self, timeout: Duration) -> bool {
        self.dispatcher.flush(timeout)
    }

    /// 进程内因队列满而丢弃的 panic 报告累计数量。
    pub fn dropped_total(&self) -> u64 {
        self.dispatcher.dropped_total()
    }
}

impl Drop for PanicHookGuard {
    fn drop(&mut self) {
        if !self.drop_flush_timeout.is_zero() {
            let _ = self.dispatcher.flush(self.drop_flush_timeout);
        }
    }
}

/// 安装进程级后台符号化 panic hook，默认在主线程 panic 时等待刷盘并链式调用原 hook。
pub fn install_panic_hook<F>(options: PanicHookOptions, reporter: F) -> PanicHookGuard
where
    F: Fn(&PanicReport) + Send + 'static,
{
    let dispatcher = PanicDispatcher::spawn(&options, reporter);
    let hook_dispatcher = dispatcher.clone();
    let main_flush_timeout = options.main_thread_flush_timeout;
    let chain_previous = options.chain_previous;
    let previous = std::panic::take_hook();

    std::panic::set_hook(Box::new(move |info| {
        let raw = capture_panic(info);
        let is_main = raw.is_main_thread;
        hook_dispatcher.enqueue(raw);
        if is_main && !main_flush_timeout.is_zero() {
            let _ = hook_dispatcher.flush(main_flush_timeout);
        }
        if chain_previous {
            previous(info);
        }
    }));

    PanicHookGuard {
        dispatcher,
        drop_flush_timeout: options.main_thread_flush_timeout,
    }
}

/// 安装默认将符号化结果写入 `tracing::error!`（target 为 `kxed::panic`）的 panic hook。
pub fn install_tracing_panic_hook(options: PanicHookOptions) -> PanicHookGuard {
    install_panic_hook(options, |report| {
        tracing::error!(
            target: "kxed::panic",
            thread = %report.thread,
            is_main_thread = report.is_main_thread,
            location = report.location.as_deref().unwrap_or("unknown"),
            dropped_before = report.dropped_before,
            message = %report.message,
            backtrace = %report.backtrace,
            "process panic captured"
        );
    })
}

fn capture_panic(info: &PanicHookInfo<'_>) -> RawPanic {
    let message = info
        .payload()
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| info.payload().downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "non-string panic payload".to_owned());
    let location = info
        .location()
        .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()));
    let thread_name = thread::current().name().unwrap_or("unnamed").to_owned();
    let is_main_thread = thread_name == "main";
    RawPanic {
        message,
        location,
        thread: thread_name,
        is_main_thread,
        backtrace: Backtrace::force_capture(),
    }
}

fn truncate_utf8(mut text: String, max_bytes: usize) -> String {
    if text.len() > max_bytes {
        let mut cut = max_bytes;
        while cut > 0 && !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::{PanicDispatcher, PanicHookOptions, PanicReport, RawPanic, truncate_utf8};
    use kxed_core::testing::EVENT_LIMIT;
    use std::backtrace::Backtrace;
    use std::sync::{Arc, Mutex};

    #[test]
    fn truncates_utf8_on_character_boundary() {
        let text = "abc中文测试".to_owned();
        assert_eq!(truncate_utf8(text.clone(), 4), "abc");
        assert_eq!(truncate_utf8(text.clone(), 6), "abc中");
        assert_eq!(truncate_utf8(text, 0), "");
    }

    #[test]
    fn background_worker_symbolizes_truncates_and_flushes() {
        let captured = Arc::new(Mutex::new(Vec::<PanicReport>::new()));
        let sink = Arc::clone(&captured);
        let options = PanicHookOptions::default()
            .with_queue_capacity(4)
            .with_max_stack_bytes(128);
        let dispatcher = PanicDispatcher::spawn(&options, move |report| {
            sink.lock().unwrap().push(report.clone());
        });

        assert!(dispatcher.enqueue(RawPanic {
            message: "boom".to_owned(),
            location: Some("src/main.rs:42:5".to_owned()),
            thread: "worker-1".to_owned(),
            is_main_thread: false,
            backtrace: Backtrace::force_capture(),
        }));
        assert!(dispatcher.flush(EVENT_LIMIT));

        let items = captured.lock().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].message, "boom");
        assert_eq!(items[0].location.as_deref(), Some("src/main.rs:42:5"));
        assert!(items[0].backtrace.len() <= 128);
        assert_eq!(items[0].dropped_before, 0);
        assert_eq!(dispatcher.dropped_total(), 0);
    }

    #[test]
    fn full_queue_drops_without_blocking_and_reports_count() {
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let (started_tx, started_rx) = std::sync::mpsc::channel::<()>();
        let captured = Arc::new(Mutex::new(Vec::<PanicReport>::new()));
        let sink = Arc::clone(&captured);
        let options = PanicHookOptions::default()
            .with_queue_capacity(1)
            .with_max_stack_bytes(64);
        let dispatcher = PanicDispatcher::spawn(&options, move |report| {
            let _ = started_tx.send(());
            if report.message == "first" {
                let _ = release_rx.recv();
            }
            sink.lock().unwrap().push(report.clone());
        });
        let make = |msg: &str| RawPanic {
            message: msg.to_owned(),
            location: None,
            thread: "t".to_owned(),
            is_main_thread: false,
            backtrace: Backtrace::disabled(),
        };
        assert!(dispatcher.enqueue(make("first")));
        started_rx.recv_timeout(EVENT_LIMIT).unwrap();
        assert!(dispatcher.enqueue(make("second")));
        assert!(!dispatcher.enqueue(make("dropped")));
        assert_eq!(dispatcher.dropped_total(), 1);
        release_tx.send(()).unwrap();
        assert!(dispatcher.flush(EVENT_LIMIT));
        assert!(dispatcher.enqueue(make("after")));
        assert!(dispatcher.flush(EVENT_LIMIT));
        let items = captured.lock().unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items.iter().map(|i| i.dropped_before).sum::<u64>(), 1);
    }
}
