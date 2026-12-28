//! 字段内容槽位的渲染与同行行容器包装。

use crate::sdui::schema::slot::render_wrapped_slot;
use crate::sdui::schema::{ClosureCtx, ElementKind, SchemaSlot};
use crate::sdui::{HtmlBuffer, Lazy, PreEscaped, RenderSink, RenderSsr};

pub(super) fn render_slot(
    kind: ElementKind,
    slot: &Option<SchemaSlot>,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    render_wrapped_slot(kind.default_classes(), slot, ctx, sink);
}

pub(super) fn render_slot_html(
    slot: &Option<SchemaSlot>,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) -> Option<String> {
    let slot = slot.as_ref()?;
    let mut buf = HtmlBuffer::new();
    let mut inner = RenderSink::new(&mut buf, sink.assets);
    slot.render(ctx, &mut inner);
    let html = buf.into_string();
    (!html.is_empty()).then_some(html)
}

pub(super) fn render_inline_row(
    row_class: &'static str,
    before: Option<(ElementKind, &str)>,
    middle: impl Fn(&mut RenderSink<'_>),
    after: Option<(ElementKind, &str)>,
    sink: &mut RenderSink<'_>,
) {
    let body = Lazy::new(|s: &mut RenderSink<'_>| {
        if let Some((kind, html)) = before {
            render_slot_div(kind, html, s);
        }
        middle(s);
        if let Some((kind, html)) = after {
            render_slot_div(kind, html, s);
        }
    });
    crate::view! { <div class={row_class}>{body}</div> }.render_to(sink);
}

fn render_slot_div(kind: ElementKind, html: &str, sink: &mut RenderSink<'_>) {
    crate::view! { <div class={kind.default_classes()}>{PreEscaped(html)}</div> }.render_to(sink);
}
