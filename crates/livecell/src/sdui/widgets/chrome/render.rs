//! 卡片外壳的 DOM 组装与标题行渲染。

use super::{MAX_COLUMN_SPAN, WidgetChrome};
use crate::hooks::{DashboardHook, HookPayload};
use crate::sdui::schema::{ClosureCtx, ElementKind, SchemaComponent};
use crate::sdui::widgets::chrome_style;
use crate::sdui::widgets::status::{self, WidgetStatus};
use crate::sdui::{Lazy, RenderSink, RenderSsr, ViewState, push_style};
use std::time::SystemTime;

impl WidgetChrome {
    pub(super) fn assemble(
        &self,
        ctx: &ClosureCtx<'_>,
        body: impl RenderSsr,
        shown: WidgetStatus,
        sink: &mut RenderSink<'_>,
    ) {
        let span = self.column_span.get(ctx).clamp(1, MAX_COLUMN_SPAN);
        let WidgetStatus {
            state,
            updated_at: updated,
            stale,
            ..
        } = shown;
        let widget_class = ElementKind::WIDGET.default_classes();
        let body_class = ElementKind::WIDGET_BODY.default_classes();
        let footer_class = ElementKind::WIDGET_FOOTER.default_classes();
        let span_style = (span > 1).then(|| format!("--kxed-widget-span:{span}"));
        let state_attr = status::state_name(&state);
        let aria_busy = (state == ViewState::Loading).then_some("true");
        let stale_attr = stale.then_some("true");
        let push_attr = self.push_transport.map(|push| push.as_str());
        let bare_attr = self.bare.then_some("true");

        let hook_ctx = ctx.render_ctx().map(|render_ctx| {
            match (self.id.as_deref(), render_ctx.hook_runtime()) {
                (Some(widget_id), Some(runtime)) => {
                    render_ctx.with_hook_ambient(runtime.ambient().with_widget(widget_id))
                }
                _ => *render_ctx,
            }
        });
        let payload = HookPayload::Widget {
            kind: self.kind.unwrap_or("widget"),
        };

        let header = Lazy::new(|s: &mut RenderSink<'_>| {
            self.write_header(ctx, updated, stale, s);
        });
        let body_content = Lazy::new(|s: &mut RenderSink<'_>| {
            if let Some(rc) = hook_ctx.as_ref() {
                rc.render_hook_to(DashboardHook::WidgetBodyBefore, payload, s);
            }
            body.render_to(s);
        });
        let footer_content = Lazy::new(|s: &mut RenderSink<'_>| {
            if let Some(content) = &self.footer {
                let inner = Lazy::new(|inner_sink: &mut RenderSink<'_>| {
                    content.render_schema(ctx, inner_sink);
                });
                s.render(crate::view! {
                    <div class={footer_class}>{&inner}</div>
                });
            }
            if let Some(rc) = hook_ctx.as_ref() {
                rc.render_hook_to(DashboardHook::WidgetFooterAfter, payload, s);
            }
        });

        sink.render(crate::view! {
            <section
                class={widget_class}
                style={span_style.as_deref()}
                data-state={state_attr}
                aria-busy={aria_busy}
                data-kxed-stale={stale_attr}
                data-livecell-push={push_attr}
                data-kxed-bare={bare_attr}
            >
                {&header}
                <div class={body_class}>{&body_content}</div>
                {&footer_content}
            </section>
        });
        push_style(sink, chrome_style());
    }

    /// 更新时间是标题行右侧的次要文字，排在 extra 之前，不单独占一条页脚。
    fn write_header(
        &self,
        ctx: &ClosureCtx<'_>,
        updated: Option<SystemTime>,
        stale: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let heading = self.heading.as_ref().map(|heading| heading.get(ctx));
        let description = self
            .description
            .as_ref()
            .map(|description| description.get(ctx));
        let has_note = status::has_freshness(updated, stale);
        let has_extra = has_note || self.extra.is_some();
        if heading.is_none() && description.is_none() && !has_extra {
            return;
        }
        let header_class = ElementKind::WIDGET_HEADER.default_classes();
        let heading_class = ElementKind::WIDGET_HEADING.default_classes();
        let desc_class = ElementKind::WIDGET_DESCRIPTION.default_classes();
        let heading_ref = heading.as_deref();
        let desc_ref = description.as_deref();
        let extra_content = Lazy::new(|s: &mut RenderSink<'_>| {
            if has_note {
                status::write_freshness(ctx, updated, stale, s);
            }
            if let Some(extra) = &self.extra {
                extra.render_schema(ctx, s);
            }
        });
        let extra_ref = &extra_content;
        sink.render(crate::view! {
            <div class={header_class}>
                @if let Some(heading) = heading_ref {
                    <h2 class={heading_class}>{heading}</h2>
                }
                @if let Some(description) = desc_ref {
                    <p class={desc_class}>{description}</p>
                }
                @if has_extra {
                    <div class="kxed-widget-extra">{extra_ref}</div>
                }
            </div>
        });
    }
}
