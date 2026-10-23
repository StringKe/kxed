//! 进程内请求记录的 tracing Layer。它挂自己的过滤器，不随 `RUST_LOG` 变化：只接 `http.request` span、业务响应与 SQL 的两条
//! TRACE 事件和 WARN 以上的日志，没有 `InspectPlugin` 开启记录时这些 callsite 在过滤器里就被挡下，事件不会构造。

mod pending;

use crate::store::InspectedRequests;
use pending::Pending;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::SystemTime;
use tracing::span::{Attributes, Id};
use tracing::subscriber::Interest;
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::{Context, Filter, Layer};
use tracing_subscriber::registry::LookupSpan;

/// kxed facade 每个 HTTP 请求一个的 span 名。
const REQUEST_SPAN: &str = "http.request";
/// facade 在业务请求产生响应头时写的 TRACE 事件所在模块。
const RESPONSE_TARGET: &str = "kxed::protocol::http::trace";
/// `kxed-plugin-seaorm` 每条语句执行后写的 TRACE 事件所在模块。
const STATEMENT_TARGET: &str = "kxed_plugin_seaorm::query_metrics";
/// sqlx 慢语句告警所在 target，`summary` 与 `db.statement` 两个字段带 SQL 原文。
const SQLX_QUERY_TARGET: &str = "sqlx::query";

/// 全局 subscriber 每进程只有一个，Layer 因此只能找进程内正在记录的那份缓冲：最后启动的 `InspectPlugin` 生效，它停机时清空。
static ACTIVE: RwLock<Option<Arc<InspectedRequests>>> = RwLock::new(None);
static ARMED: AtomicBool = AtomicBool::new(false);
static INSTALLED: AtomicBool = AtomicBool::new(false);

/// 记录请求的 tracing Layer，带自己的过滤器。kxed facade 开了 `inspect` feature 时 `Logging::init` 自动装上它；
/// 自己安装 subscriber 的应用写 `tracing_subscriber::registry().with(kxed_plugin_inspect::layer())`。
/// 不要经 `Logging::layer` 追加：那里的层套用 `RUST_LOG` 的过滤器，`RUST_LOG=warn` 时就看不到请求 span。
pub fn layer<S>() -> impl Layer<S> + Send + Sync + 'static
where
    S: Subscriber + for<'span> LookupSpan<'span>,
{
    InspectLayer.with_filter(Recorded)
}

pub(crate) fn arm(requests: Arc<InspectedRequests>) {
    *ACTIVE.write().unwrap_or_else(PoisonError::into_inner) = Some(requests);
    ARMED.store(true, Ordering::Release);
}

pub(crate) fn disarm(requests: &Arc<InspectedRequests>) {
    let mut active = ACTIVE.write().unwrap_or_else(PoisonError::into_inner);
    if active
        .as_ref()
        .is_some_and(|current| Arc::ptr_eq(current, requests))
    {
        *active = None;
        ARMED.store(false, Ordering::Release);
    }
}

/// 进程里有没有装上过这个 Layer；`InspectPlugin` 开启记录却没装时写一条 warn。
pub(crate) fn installed() -> bool {
    INSTALLED.load(Ordering::Acquire)
}

fn active() -> Option<Arc<InspectedRequests>> {
    ACTIVE
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

fn wanted(metadata: &Metadata<'_>) -> bool {
    if metadata.is_span() {
        return metadata.name() == REQUEST_SPAN;
    }
    let level = *metadata.level();
    level <= Level::WARN
        || (level == Level::TRACE
            && matches!(metadata.target(), RESPONSE_TARGET | STATEMENT_TARGET))
}

struct Recorded;

impl<S> Filter<S> for Recorded {
    fn enabled(&self, metadata: &Metadata<'_>, _: &Context<'_, S>) -> bool {
        ARMED.load(Ordering::Acquire) && wanted(metadata)
    }

    fn callsite_enabled(&self, metadata: &'static Metadata<'static>) -> Interest {
        match wanted(metadata) {
            true => Interest::sometimes(),
            false => Interest::never(),
        }
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(LevelFilter::TRACE)
    }
}

struct InspectLayer;

impl<S> Layer<S> for InspectLayer
where
    S: Subscriber + for<'span> LookupSpan<'span>,
{
    fn on_layer(&mut self, _: &mut S) {
        INSTALLED.store(true, Ordering::Release);
    }

    fn on_new_span(&self, attributes: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        if attributes.metadata().name() != REQUEST_SPAN {
            return;
        }
        if let Some(span) = ctx.span(id) {
            let mut pending = Pending::new(SystemTime::now());
            attributes.record(&mut pending);
            span.extensions_mut().insert(pending);
        }
    }

    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        let Some(scope) = ctx.event_scope(event) else {
            return;
        };
        for span in scope {
            if let Some(pending) = span.extensions_mut().get_mut::<Pending>() {
                pending.observe(event);
                return;
            }
        }
    }

    fn on_close(&self, id: Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(&id) else {
            return;
        };
        let finished = span.extensions_mut().remove::<Pending>();
        let request = finished.and_then(Pending::finish);
        if let (Some(request), Some(requests)) = (request, active()) {
            requests.push(request);
        }
    }
}
