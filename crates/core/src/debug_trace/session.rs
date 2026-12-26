//! 请求级 `DebugTraceSession`、零开销原子开关与 `tokio::task_local!` 传播作用域。

use super::injection::{DebugBarInjection, DebugBarSummary};
use super::redact::{redact_fields, truncate_text};
use super::types::{TraceEntry, TraceLogRecord, TraceSeverity, TraceSpanRecord, TraceThresholds};
use crate::sync::Mutex;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

/// 进程内当前活跃的调试会话计数；为 0 时 `is_recording()` 一次 Relaxed 读取即返，零堆分配。
/// 用 std 原子：static 只能 const 构造而 loom 原子没有 const new，这个 Relaxed 计数也不需要 loom 建模。
static ACTIVE_SCOPES: AtomicUsize = AtomicUsize::new(0);

tokio::task_local! {
    static CURRENT_TRACE: Arc<DebugTraceSession>;
}

/// 单条 trace 的内存与条目硬上限，防止慢页或循环查询无限占用内存。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DebugTraceLimits {
    pub max_spans: usize,
    pub max_entries_per_panel: usize,
    pub max_logs: usize,
    pub max_bytes: usize,
}

impl Default for DebugTraceLimits {
    fn default() -> Self {
        Self {
            max_spans: 512,
            max_entries_per_panel: 256,
            max_logs: 128,
            max_bytes: 256 * 1024,
        }
    }
}

/// 单次受权请求封存前的原始采集数据快照。
#[derive(Clone, Debug)]
pub struct DebugTraceSnapshot {
    pub trace_id: String,
    pub owner_subject: String,
    pub method: String,
    pub route: String,
    pub request_id: String,
    pub status: u16,
    pub duration_us: u64,
    pub response_bytes: usize,
    pub truncated: bool,
    pub spans: Vec<TraceSpanRecord>,
    pub logs: Vec<TraceLogRecord>,
    pub panels: BTreeMap<String, Vec<TraceEntry>>,
}

struct SessionBuffer {
    status: u16,
    route: String,
    response_bytes: usize,
    estimated_bytes: usize,
    truncated: bool,
    spans: Vec<TraceSpanRecord>,
    logs: Vec<TraceLogRecord>,
    panels: BTreeMap<String, Vec<TraceEntry>>,
}

/// 单次受权请求/交互的采集会话，通过 `tokio::task_local!` 在整个异步调用栈共享。
pub struct DebugTraceSession {
    trace_id: String,
    owner_subject: String,
    endpoint: String,
    locale: String,
    method: String,
    request_id: String,
    started_at: Instant,
    limits: DebugTraceLimits,
    thresholds: TraceThresholds,
    inject_html: bool,
    buffer: Mutex<SessionBuffer>,
}

impl DebugTraceSession {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        trace_id: String,
        owner_subject: String,
        endpoint: String,
        locale: String,
        method: String,
        route: String,
        request_id: String,
        limits: DebugTraceLimits,
        thresholds: TraceThresholds,
    ) -> Self {
        Self {
            trace_id,
            owner_subject,
            endpoint,
            locale,
            method,
            request_id,
            started_at: Instant::now(),
            limits,
            thresholds,
            inject_html: true,
            buffer: Mutex::new(SessionBuffer {
                status: 200,
                route,
                response_bytes: 0,
                estimated_bytes: 0,
                truncated: false,
                spans: Vec::new(),
                logs: Vec::new(),
                panels: BTreeMap::new(),
            }),
        }
    }

    /// 控制该会话是否允许向 HTML 响应注入调试条，旁路采集（如 Inspect）应设为 `false`。
    pub fn with_html_injection(mut self, allow: bool) -> Self {
        self.inject_html = allow;
        self
    }

    pub fn allows_html_injection(&self) -> bool {
        self.inject_html
    }

    pub fn trace_id(&self) -> &str {
        &self.trace_id
    }

    pub fn owner_subject(&self) -> &str {
        &self.owner_subject
    }

    pub fn thresholds(&self) -> TraceThresholds {
        self.thresholds
    }

    pub fn elapsed_us(&self) -> u64 {
        u64::try_from(self.started_at.elapsed().as_micros()).unwrap_or(u64::MAX)
    }

    pub fn set_route(&self, route: impl Into<String>) {
        self.buffer.lock().route = route.into();
    }

    pub fn set_response_meta(&self, status: u16, response_bytes: usize) {
        let mut guard = self.buffer.lock();
        guard.status = status;
        guard.response_bytes = response_bytes;
    }

    /// 写入一条插件自报事件（自动填充偏移、脱敏字段并检查硬上限）。
    pub fn push_entry(&self, mut entry: TraceEntry) {
        if entry.offset_us == 0 {
            entry.offset_us = self.elapsed_us();
        }
        entry.summary = truncate_text(&entry.summary, 2048);
        entry.fields = redact_fields(entry.fields);
        let cost = estimate_entry_bytes(&entry);
        let mut guard = self.buffer.lock();
        if guard.estimated_bytes.saturating_add(cost) > self.limits.max_bytes {
            guard.truncated = true;
            return;
        }
        let bucket = guard.panels.entry(entry.panel_id.to_string()).or_default();
        if bucket.len() >= self.limits.max_entries_per_panel {
            guard.truncated = true;
            return;
        }
        bucket.push(entry);
        guard.estimated_bytes = guard.estimated_bytes.saturating_add(cost);
    }

    /// 写入一条由 `DebugTracingLayer` 采集的 Span 记录。
    pub fn push_span(&self, mut span: TraceSpanRecord) {
        span.fields = redact_fields(span.fields);
        let cost = span.name.len() + span.target.len() + span.fields.len() * 48 + 96;
        let mut guard = self.buffer.lock();
        if guard.spans.len() >= self.limits.max_spans
            || guard.estimated_bytes.saturating_add(cost) > self.limits.max_bytes
        {
            guard.truncated = true;
            return;
        }
        guard.estimated_bytes = guard.estimated_bytes.saturating_add(cost);
        guard.spans.push(span);
    }

    /// 写入一条请求作用域内的日志记录。
    pub fn push_log(&self, mut log: TraceLogRecord) {
        log.message = truncate_text(&log.message, 1024);
        log.fields = redact_fields(log.fields);
        let cost = log.message.len() + log.target.len() + log.fields.len() * 48 + 64;
        let mut guard = self.buffer.lock();
        if guard.logs.len() >= self.limits.max_logs
            || guard.estimated_bytes.saturating_add(cost) > self.limits.max_bytes
        {
            guard.truncated = true;
            return;
        }
        guard.estimated_bytes = guard.estimated_bytes.saturating_add(cost);
        guard.logs.push(log);
    }

    /// 生成供 `DocumentHook::BodyEnd` / `SsrDocumentHook` 写入首屏节点的紧凑注入数据。
    pub fn injection(&self) -> DebugBarInjection {
        let guard = self.buffer.lock();
        let mut badges = BTreeMap::new();
        let mut warnings = 0_usize;
        for (panel, entries) in &guard.panels {
            badges.insert(panel.clone(), entries.len().to_string());
            warnings += entries
                .iter()
                .filter(|entry| entry.severity >= TraceSeverity::Warn)
                .count();
        }
        if guard.response_bytes > self.thresholds.large_html_bytes {
            warnings += 1;
        }
        DebugBarInjection {
            trace_id: self.trace_id.clone(),
            endpoint: self.endpoint.clone(),
            locale: self.locale.clone(),
            summary: DebugBarSummary {
                status: guard.status,
                method: self.method.clone(),
                route: guard.route.clone(),
                duration_ms: (self.elapsed_us() as f64) / 1000.0,
                warnings,
                badges,
            },
        }
    }

    /// 导出当前采集快照供 `DebugBarPlugin` 聚合各插件面板并写入环形缓冲。
    pub fn snapshot(&self) -> DebugTraceSnapshot {
        let guard = self.buffer.lock();
        DebugTraceSnapshot {
            trace_id: self.trace_id.clone(),
            owner_subject: self.owner_subject.clone(),
            method: self.method.clone(),
            route: guard.route.clone(),
            request_id: self.request_id.clone(),
            status: guard.status,
            duration_us: self.elapsed_us(),
            response_bytes: guard.response_bytes,
            truncated: guard.truncated,
            spans: guard.spans.clone(),
            logs: guard.logs.clone(),
            panels: guard.panels.clone(),
        }
    }
}

fn estimate_entry_bytes(entry: &TraceEntry) -> usize {
    let group = entry.group_key.as_ref().map_or(0, String::len);
    let fields_bytes = entry.fields.iter().fold(0_usize, |acc, (k, v)| {
        acc.saturating_add(k.len() + 16)
            .saturating_add(super::redact::estimate_json_bytes(v, 0))
    });
    entry.panel_id.len() + entry.event_type.len() + entry.summary.len() + group + fields_bytes + 96
}

struct ScopeCounterGuard;

impl ScopeCounterGuard {
    fn enter() -> Self {
        ACTIVE_SCOPES.fetch_add(1, Ordering::Relaxed);
        Self
    }
}

impl Drop for ScopeCounterGuard {
    fn drop(&mut self) {
        ACTIVE_SCOPES.fetch_sub(1, Ordering::Relaxed);
    }
}

/// 快速判断当前异步任务是否处于受权调试采集作用域内；关闭态仅做一次 Relaxed 原子读。
#[inline]
pub fn is_recording() -> bool {
    ACTIVE_SCOPES.load(Ordering::Relaxed) > 0 && CURRENT_TRACE.try_with(|_| ()).is_ok()
}

/// 获取当前异步任务绑定的调试会话句柄。
#[inline]
pub fn current_session() -> Option<Arc<DebugTraceSession>> {
    (ACTIVE_SCOPES.load(Ordering::Relaxed) > 0)
        .then(|| CURRENT_TRACE.try_with(Arc::clone).ok())
        .flatten()
}

/// 获取当前请求可用于 HTML 注入的调试条摘要；非调试请求或仅旁路采集会话返回 `None`。
#[inline]
pub fn current_injection() -> Option<DebugBarInjection> {
    current_session()
        .filter(|session| session.allows_html_injection())
        .map(|session| session.injection())
}

/// 直接写入一条插件事件；非调试态静默跳过。
#[inline]
pub fn record(entry: TraceEntry) {
    if let Some(session) = current_session() {
        session.push_entry(entry);
    }
}

/// 惰性构造并写入一条插件事件：关闭态绝不调用闭包，实现零字符串格式化与零堆分配。
#[inline]
pub fn record_with(build: impl FnOnce() -> TraceEntry) {
    if let Some(session) = current_session() {
        session.push_entry(build());
    }
}

/// 写入一条 Span 记录（供 `DebugTracingLayer` 调用）。
#[inline]
pub fn record_span(span: TraceSpanRecord) {
    if let Some(session) = current_session() {
        session.push_span(span);
    }
}

/// 写入一条请求日志记录（供 `DebugTracingLayer` 调用）。
#[inline]
pub fn record_log(log: TraceLogRecord) {
    if let Some(session) = current_session() {
        session.push_log(log);
    }
}

/// 在给定 `DebugTraceSession` 作用域内执行异步块，并在退出或取消时准确维护活跃计数。
pub async fn scope<F: Future>(session: Arc<DebugTraceSession>, future: F) -> F::Output {
    let _guard = ScopeCounterGuard::enter();
    CURRENT_TRACE.scope(session, future).await
}

/// 若当前任务处于调试作用域中，将其传播给派生的子异步块；否则直接执行，零额外开销。
pub async fn propagate<F: Future>(future: F) -> F::Output {
    match current_session() {
        Some(session) => scope(session, future).await,
        None => future.await,
    }
}
