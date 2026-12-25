//! 独立过滤的 `DebugTracingLayer`：仅在 `DebugBarPlugin` 开启且当前任务处于受权调试作用域内时采集 Span 与日志。

use kxed_core::debug_trace::{
    TraceLogRecord, TraceSpanRecord, current_session, is_recording, record_log, record_span,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::Interest;
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::{Context, Filter, Layer};
use tracing_subscriber::registry::LookupSpan;

static ARMED_COUNT: AtomicUsize = AtomicUsize::new(0);
static INSTALLED: AtomicBool = AtomicBool::new(false);

/// 返回挂在全局 `tracing_subscriber::Registry` 上的调试条采集层。
/// `debug-bar` feature 下由 `kxed::logging` 自动安装；自装 subscriber 的应用亦可手动 `.with(layer())`。
pub fn layer<S>() -> impl Layer<S> + Send + Sync + 'static
where
    S: Subscriber + for<'span> LookupSpan<'span>,
{
    DebugTracingLayer.with_filter(ActiveFilter)
}

pub(crate) fn arm() {
    ARMED_COUNT.fetch_add(1, Ordering::Release);
}

pub(crate) fn disarm() {
    ARMED_COUNT.fetch_sub(1, Ordering::AcqRel);
}

pub(crate) fn is_installed() -> bool {
    INSTALLED.load(Ordering::Acquire)
}

fn is_armed() -> bool {
    ARMED_COUNT.load(Ordering::Acquire) > 0
}

struct ActiveFilter;

impl<S> Filter<S> for ActiveFilter {
    fn enabled(&self, metadata: &Metadata<'_>, _: &Context<'_, S>) -> bool {
        if !is_armed() || !is_recording() {
            return false;
        }
        if metadata.is_span() {
            return true;
        }
        *metadata.level() <= Level::INFO
    }

    fn callsite_enabled(&self, metadata: &'static Metadata<'static>) -> Interest {
        if metadata.is_span() || *metadata.level() <= Level::INFO {
            Interest::sometimes()
        } else {
            Interest::never()
        }
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(LevelFilter::DEBUG)
    }
}

struct SpanTiming {
    trace_id: String,
    parent_id: Option<u64>,
    name: String,
    target: String,
    level: String,
    offset_us: u64,
    created_at: Instant,
    entered_at: Option<Instant>,
    busy_us: u64,
    fields: BTreeMap<String, Value>,
}

struct DebugTracingLayer;

impl<S> Layer<S> for DebugTracingLayer
where
    S: Subscriber + for<'span> LookupSpan<'span>,
{
    fn on_layer(&mut self, _: &mut S) {
        INSTALLED.store(true, Ordering::Release);
    }

    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let Some(session) = current_session() else {
            return;
        };
        let Some(span) = ctx.span(id) else {
            return;
        };
        let parent_id = span.parent().map(|parent| parent.id().into_u64());
        let mut visitor = FieldVisitor::default();
        attrs.record(&mut visitor);
        let meta = attrs.metadata();
        let timing = SpanTiming {
            trace_id: session.trace_id().to_owned(),
            parent_id,
            name: meta.name().to_owned(),
            target: meta.target().to_owned(),
            level: meta.level().to_string(),
            offset_us: session.elapsed_us(),
            created_at: Instant::now(),
            entered_at: None,
            busy_us: 0,
            fields: visitor.fields,
        };
        span.extensions_mut().insert(timing);
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else {
            return;
        };
        let mut exts = span.extensions_mut();
        if let Some(timing) = exts.get_mut::<SpanTiming>() {
            let mut visitor = FieldVisitor::default();
            values.record(&mut visitor);
            timing.fields.extend(visitor.fields);
        }
    }

    fn on_enter(&self, id: &Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else {
            return;
        };
        let mut exts = span.extensions_mut();
        if let Some(timing) = exts.get_mut::<SpanTiming>() {
            timing.entered_at = Some(Instant::now());
        }
    }

    fn on_exit(&self, id: &Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else {
            return;
        };
        let mut exts = span.extensions_mut();
        if let Some(timing) = exts.get_mut::<SpanTiming>() {
            if let Some(entered) = timing.entered_at.take() {
                let delta = u64::try_from(entered.elapsed().as_micros()).unwrap_or(u64::MAX);
                timing.busy_us = timing.busy_us.saturating_add(delta);
            }
        }
    }

    fn on_close(&self, id: Id, ctx: Context<'_, S>) {
        let Some(session) = current_session() else {
            return;
        };
        let Some(span) = ctx.span(&id) else {
            return;
        };
        let Some(timing) = span.extensions_mut().remove::<SpanTiming>() else {
            return;
        };
        if timing.trace_id != session.trace_id() {
            return;
        }
        let duration_us =
            u64::try_from(timing.created_at.elapsed().as_micros()).unwrap_or(u64::MAX);
        record_span(TraceSpanRecord {
            span_id: id.into_u64(),
            parent_id: timing.parent_id,
            name: timing.name,
            target: timing.target,
            level: timing.level,
            offset_us: timing.offset_us,
            duration_us,
            self_us: timing.busy_us.min(duration_us),
            fields: timing.fields,
        });
    }

    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let Some(session) = current_session() else {
            return;
        };
        let meta = event.metadata();
        if *meta.level() > Level::INFO {
            return;
        }
        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);
        let message = visitor
            .fields
            .remove("message")
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        record_log(TraceLogRecord {
            offset_us: session.elapsed_us(),
            level: meta.level().to_string(),
            target: meta.target().to_owned(),
            message,
            fields: visitor.fields,
        });
    }
}

#[derive(Default)]
struct FieldVisitor {
    fields: BTreeMap<String, Value>,
}

impl Visit for FieldVisitor {
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.fields
            .insert(field.name().to_owned(), Value::from(value));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.fields
            .insert(field.name().to_owned(), Value::from(value));
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.fields
            .insert(field.name().to_owned(), Value::from(value));
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        if let Some(num) = serde_json::Number::from_f64(value) {
            self.fields
                .insert(field.name().to_owned(), Value::Number(num));
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.fields
            .insert(field.name().to_owned(), Value::String(value.to_owned()));
    }

    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        self.fields
            .insert(field.name().to_owned(), Value::String(value.to_string()));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.fields
            .insert(field.name().to_owned(), Value::String(format!("{value:?}")));
    }
}
