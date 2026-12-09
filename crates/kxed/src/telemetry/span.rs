use crate::protocol::http::TraceParent;
use kxed_core::TraceContext;
use opentelemetry::trace::{SpanContext, SpanId, TraceContextExt, TraceFlags, TraceId, TraceState};
use tracing_opentelemetry::OpenTelemetrySpanExt;

/// 入站 `traceparent` 作为远端父节点，必须在 span 第一次 enter 之前设置；没有安装 OTel layer 时 `set_parent` 返回错误，按未导出处理。
/// 随后把 OTel 继承或新生成的 trace id 写回 `trace_id` 字段，日志与导出的 trace 用同一个 id。
pub(crate) fn link(span: &tracing::Span, trace: Option<TraceParent>) {
    if !super::traces_installed() {
        return;
    }
    if let Some(trace) = trace {
        let remote = SpanContext::new(
            TraceId::from_bytes(trace.trace_id),
            SpanId::from_bytes(trace.parent_id),
            TraceFlags::new(trace.flags),
            true,
            TraceState::default(),
        );
        if span
            .set_parent(opentelemetry::Context::new().with_remote_span_context(remote))
            .is_err()
        {
            return;
        }
    }
    let context = span.context();
    let span_context = context.span().span_context().clone();
    if span_context.is_valid() {
        span.record("trace_id", span_context.trace_id().to_string().as_str());
    }
}

/// capability 经 `kxed_core::trace` 读写跨进程上下文；OTel layer 装好之后才安装，未导出时它们照常返回 `None`。
pub(crate) fn install_hooks() {
    kxed_core::trace::install(current, instrument);
}

fn current() -> Option<TraceContext> {
    let context = tracing::Span::current().context();
    let span = context.span();
    let span_context = span.span_context();
    span_context.is_valid().then(|| TraceContext {
        trace_id: span_context.trace_id().to_bytes(),
        span_id: span_context.span_id().to_bytes(),
        flags: span_context.trace_flags().to_u8(),
    })
}

/// span 名在 tracing 里必须是编译期常量：capability 经 SPI 传入的名字各写一个字面量，日志与导出用同一个名字；
/// 没有字面量的名字不建 span，`code-shape` 核对每个 `trace::instrument` 的名字都在这里有一行。
fn instrument(parent: &TraceContext, name: &'static str) -> tracing::Span {
    let span = match name {
        "event.handle" => tracing::info_span!("event.handle"),
        "resident.handle" => tracing::info_span!("resident.handle"),
        "task.run" => tracing::info_span!("task.run"),
        "mesh.handle" => tracing::info_span!("mesh.handle"),
        "outbox.deliver" => tracing::info_span!("outbox.deliver"),
        _ => return tracing::Span::none(),
    };
    let remote = SpanContext::new(
        TraceId::from_bytes(parent.trace_id),
        SpanId::from_bytes(parent.span_id),
        TraceFlags::new(parent.flags),
        true,
        TraceState::default(),
    );
    let _ = span.set_parent(opentelemetry::Context::new().with_remote_span_context(remote));
    span
}
