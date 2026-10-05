use crate::protocol::http::TraceParent;
use opentelemetry::trace::{SpanContext, SpanId, TraceContextExt, TraceFlags, TraceId, TraceState};
use tracing_opentelemetry::OpenTelemetrySpanExt;

/// 入站 `traceparent` 作为远端父节点，必须在 span 第一次 enter 之前设置；没有安装 OTel layer 时
/// `set_parent` 返回错误，按未导出处理。随后把 OTel 继承或新生成的 trace id 写回 `trace_id` 字段，
/// 日志与导出的 trace 用同一个 id。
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
