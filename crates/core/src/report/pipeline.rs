use super::{ErrorEvent, ErrorReporter};
use kxed_utils::log_gate::KeyedLogWindow;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, LazyLock};
use std::time::Instant;

pub const DROP_METRIC: &str = "kxed_error_report_drop_total";
/// 上报线程跟不上时最多积压的事件数；事件只有分类与定位字段，满载约占几百 KiB。
const QUEUE_CAPACITY: usize = 1024;

/// 进程内同时只有一个 App 运行（`APP_SLOT`），下一个 App 启动时整体替换；前一个上报线程在队列清空后退出。
static ACTIVE: parking_lot::RwLock<Option<Arc<Pipeline>>> = parking_lot::RwLock::new(None);
static REPORTER_PANICS: LazyLock<KeyedLogWindow<()>> =
    LazyLock::new(KeyedLogWindow::default_window);

/// App 收集的上报设置，`App::report_errors`、`App::dont_report` 与 `App::report_sample` 写入这里。
#[derive(Clone)]
pub struct ErrorReporting {
    reporters: Vec<Arc<dyn ErrorReporter>>,
    dont_report: Vec<String>,
    sample: f64,
}

impl Default for ErrorReporting {
    fn default() -> Self {
        Self {
            reporters: Vec::new(),
            dont_report: Vec::new(),
            sample: 1.0,
        }
    }
}

impl std::fmt::Debug for ErrorReporting {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ErrorReporting")
            .field("reporters", &self.reporters.len())
            .field("dont_report", &self.dont_report)
            .field("sample", &self.sample)
            .finish()
    }
}

impl ErrorReporting {
    pub fn reporter(&mut self, reporter: impl ErrorReporter) {
        self.reporters.push(Arc::new(reporter));
    }

    /// 这些 `AppErr` code 的事件不上报，例如业务上预期的 `conflict`。
    pub fn dont_report<I>(&mut self, codes: I)
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        let codes = codes.into_iter();
        self.dont_report
            .extend(codes.map(|code| code.as_ref().to_owned()));
    }

    /// 上报比例，`1.0` 全部上报，`0.0` 全部不报；超出 `0..=1` 或不是有限数时返回错误，App 据此让预检与启动同样失败。
    pub fn sample(&mut self, rate: f64) -> Result<(), ReportingError> {
        if !(0.0..=1.0).contains(&rate) {
            return Err(ReportingError::InvalidSample(rate));
        }
        self.sample = rate;
        Ok(())
    }

    /// 只由 facade 的 `App::start` 调用：它替换本进程的上报设置，应用自己调用的结果会在启动时被覆盖。
    /// 没有 reporter 时只清除上一个 App 留下的设置。
    #[doc(hidden)]
    pub fn install(&self) -> Result<(), ReportingError> {
        let pipeline = if self.reporters.is_empty() {
            None
        } else {
            Some(Arc::new(self.start(QUEUE_CAPACITY)?))
        };
        *ACTIVE.write() = pipeline;
        Ok(())
    }

    fn start(&self, capacity: usize) -> Result<Pipeline, ReportingError> {
        let (sender, receiver) = sync_channel(capacity);
        let reporters = self.reporters.clone();
        std::thread::Builder::new()
            .name("kxed-error-report".to_owned())
            .spawn(move || deliver_all(&receiver, &reporters))
            .map_err(ReportingError::Spawn)?;
        Ok(Pipeline {
            sender,
            dont_report: self.dont_report.clone().into_boxed_slice(),
            sample: self.sample,
            drops: AtomicU64::new(0),
        })
    }
}

/// 在已安装 metrics recorder 之后调用，让丢弃计数在第一次丢弃之前以 0 出现；没有 reporter 时不导出。
pub fn register_metrics() {
    if ACTIVE.read().is_some() {
        metrics::counter!(DROP_METRIC).increment(0);
    }
}

/// 是否登记了 reporter；没有时，失败处自己写一条 `error` 日志。
#[doc(hidden)]
pub fn is_reporting() -> bool {
    ACTIVE.read().is_some()
}

/// 框架在错误产生处调用；没有 reporter 时不构造事件。
#[doc(hidden)]
pub fn report_error(event: impl FnOnce() -> ErrorEvent) {
    let Some(pipeline) = ACTIVE.read().clone() else {
        return;
    };
    pipeline.submit(event());
}

pub(super) struct Pipeline {
    sender: SyncSender<ErrorEvent>,
    dont_report: Box<[String]>,
    sample: f64,
    drops: AtomicU64,
}

impl Pipeline {
    fn submit(&self, event: ErrorEvent) {
        let ignored = event
            .code
            .as_deref()
            .is_some_and(|code| self.dont_report.iter().any(|skipped| skipped == code));
        if ignored || !sampled(self.sample) {
            return;
        }
        if self.sender.try_send(event).is_err() {
            self.drops.fetch_add(1, Ordering::Relaxed);
            metrics::counter!(DROP_METRIC).increment(1);
        }
    }
}

/// 每次取新的 `RandomState`：它的密钥逐次变化，散列结果足以做抽样，不必为此引入随机数依赖。
fn sampled(rate: f64) -> bool {
    if rate >= 1.0 {
        return true;
    }
    let draw = RandomState::new().hash_one(0_u8);
    (draw as f64 / u64::MAX as f64) < rate
}

fn deliver_all(receiver: &Receiver<ErrorEvent>, reporters: &[Arc<dyn ErrorReporter>]) {
    for event in receiver {
        for reporter in reporters {
            deliver(reporter.as_ref(), &event);
        }
    }
}

/// reporter 的 panic 不能让上报线程退出，也不能再上报成新事件，否则一个坏 reporter 会自激。
fn deliver(reporter: &dyn ErrorReporter, event: &ErrorEvent) {
    let reported = std::panic::catch_unwind(AssertUnwindSafe(|| {
        crate::within_handler(|| reporter.report(event));
    }));
    if reported.is_err() {
        let location = crate::take_handler_panic_location();
        if let Some(suppressed) = REPORTER_PANICS.admit((), Instant::now()) {
            tracing::error!(
                category = "panic",
                location = location.as_deref(),
                suppressed,
                "error reporter panicked; the event is skipped"
            );
        }
    }
}

#[non_exhaustive]
#[derive(Debug)]
pub enum ReportingError {
    InvalidSample(f64),
    Spawn(std::io::Error),
}

impl std::fmt::Display for ReportingError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidSample(rate) => write!(
                formatter,
                "App::report_sample must be between 0 and 1, got {rate}"
            ),
            Self::Spawn(error) => write!(formatter, "error report thread failed to start: {error}"),
        }
    }
}

impl std::error::Error for ReportingError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Spawn(error) => Some(error),
            Self::InvalidSample(_) => None,
        }
    }
}

#[cfg(test)]
impl ErrorReporting {
    pub(super) fn start_with_capacity(&self, capacity: usize) -> Arc<Pipeline> {
        Arc::new(self.start(capacity).expect("report thread"))
    }
}

#[cfg(test)]
pub(super) fn submit_to(pipeline: &Pipeline, event: ErrorEvent) {
    pipeline.submit(event);
}

#[cfg(test)]
pub(super) fn drops(pipeline: &Pipeline) -> u64 {
    pipeline.drops.load(Ordering::Relaxed)
}
