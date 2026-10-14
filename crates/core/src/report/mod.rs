//! 错误上报合同：框架在 HTTP 5xx、Task 失败结算、Event 订阅者失败与被兜住的 handler panic 处产生 [`ErrorEvent`]，
//! 业务经 `ctx.report(&error)` 上报自己处理掉的失败，都交给 `App::report_errors` 注册的 [`ErrorReporter`]。
//! 上报在独立线程上执行，队列满时丢弃并计入 `kxed_error_report_dropped_total`。

mod context;
mod pipeline;

pub use pipeline::ReportingError;
/// App 组装与框架产生事件处用，应用经 `App::report_errors`、`dont_report`、`report_sample` 设置上报，经 `ctx.report` 上报。
#[doc(hidden)]
pub use pipeline::{register_metrics, report_error, ErrorReporting, DROPPED_METRIC};

/// 接收框架上报的错误，例如转发给 Sentry 或告警系统；闭包 `Fn(&ErrorEvent)` 直接实现它。
/// `report` 在专用线程上逐条串行调用，慢的实现只让队列积压到上限后丢弃新事件，不阻塞请求与 Task。
/// ```
/// use kxed_core::report::{ErrorEvent, ErrorReporter, ErrorSource};
///
/// struct Stderr;
///
/// impl ErrorReporter for Stderr {
///     fn report(&self, event: &ErrorEvent) {
///         if let ErrorSource::Http { route, status, .. } = &event.source {
///             eprintln!("{status} on {route}, request {:?}", event.request_id);
///         }
///     }
/// }
/// ```
pub trait ErrorReporter: Send + Sync + 'static {
    fn report(&self, event: &ErrorEvent);
}

impl<F> ErrorReporter for F
where
    F: Fn(&ErrorEvent) + Send + Sync + 'static,
{
    fn report(&self, event: &ErrorEvent) {
        self(event);
    }
}

/// 错误发生在哪一类执行面。业务填写的 message 可能含用户数据，事件只带分类、code 与定位信息。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ErrorSource {
    /// handler 返回 5xx；`route` 是路由模板，没有匹配时为 `unmatched`。
    Http {
        method: String,
        route: String,
        status: u16,
    },
    /// Task 以 `Err` 结算为 `failed`、进入死信为 `dead` 或反复接管后放弃为 `lost`；panic 结算的 `failed` 只报 `Panic`。
    Task { name: String, status: &'static str },
    /// Event 订阅者返回 `Err`，含 durable 订阅者的每次失败投递。
    Event { name: String, handler: String },
    /// 被框架兜住的用户代码 panic；`surface` 是协议名（`http`、`websocket`、`tcp`、`udp`、`dispatch`）或
    /// `task`、`event`、`resident`、`plugin`、`command`，同步回调是 `callback`。
    Panic { surface: &'static str },
    /// 业务经 `ctx.report(&error)` 主动上报；`location` 是调用 `report` 的那一行。
    Reported,
}

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorEvent {
    pub source: ErrorSource,
    /// `AppErr` 的 code，[`ErrorReporting::dont_report`] 按它过滤。
    pub code: Option<String>,
    /// 出错的源码位置 `file:line:column`：panic 的位置，或 `AppErr::internal` 与 `?` 把字符串、io、配置错误转成 500 的那一行。
    /// 没有 code 的 500 靠它归并与定位；显式写状态码的 `AppErr::new`、Task 与 Event 的失败没有位置。
    pub location: Option<String>,
    pub request_id: Option<String>,
    /// 32 位十六进制 W3C trace id，只在安装了 trace 钩子（`otel`）且当前执行点有 trace 时存在。
    pub trace_id: Option<String>,
}

impl ErrorEvent {
    /// 在产生错误的执行点调用，`trace_id` 取自当前 trace 上下文。
    pub fn new(source: ErrorSource) -> Self {
        Self {
            source,
            code: None,
            location: None,
            request_id: None,
            trace_id: crate::trace::current().map(|context| hex(&context.trace_id)),
        }
    }

    pub fn code(mut self, code: Option<&str>) -> Self {
        self.code = code.map(str::to_owned);
        self
    }

    pub fn location(mut self, location: Option<&str>) -> Self {
        self.location = location.map(str::to_owned);
        self
    }

    pub fn request_id(mut self, request_id: Option<&str>) -> Self {
        self.request_id = request_id.map(str::to_owned);
        self
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

#[cfg(test)]
mod tests;
