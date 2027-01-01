//! 卡片外壳的 DOM 组装与标题行渲染。

use super::{MAX_COLUMN_SPAN, WidgetChrome};
use crate::hooks::{DashboardHook, HookPayload};
use crate::sdui::schema::{ClosureCtx, ElementKind, SchemaComponent};
use crate::sdui::widgets::chrome_style;
use crate::sdui::widgets::status::{self, WidgetStatus};
use crate::sdui::{HtmlBuffer, Lazy, PreEscaped, RenderSink, RenderSsr, ViewState, push_style};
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
        let framed = self.frame.is_some();
        let unready_frame = self.frame.as_ref().filter(|_| state != ViewState::Ready);
        let bare_attr = (self.bare || framed).then_some("true");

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
            self.write_header(ctx, framed, updated, stale, s);
        });
        let body_content = Lazy::new(|s: &mut RenderSink<'_>| {
            if let Some(rc) = hook_ctx.as_ref() {
                rc.render_hook_to(DashboardHook::WidgetBodyBefore, payload, s);
            }
            match unready_frame {
                Some(frame) => {
                    let mut html = HtmlBuffer::new();
                    body.render_to(&mut RenderSink::new(&mut html, s.assets));
                    frame(ctx, html.into_string(), s);
                }
                None => body.render_to(s),
            }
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

    /// 更新时间是标题行右侧的次要文字，排在 extra 之前，不单独占一条页脚。标题由 body 自己画时，这里只留更新时间。
    fn write_header(
        &self,
        ctx: &ClosureCtx<'_>,
        framed: bool,
        updated: Option<SystemTime>,
        stale: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let heading = self
            .heading
            .as_ref()
            .filter(|_| !framed)
            .map(|heading| heading.get(ctx));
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
        let icon = self.icon.clone().or_else(|| {
            self.default_icon
                .filter(|_| !ctx.under_section_icon())
                .map(crate::sdui::Icon::to_html)
        });
        let icon_ref = icon.as_ref().map(|icon| icon.0.as_str());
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
        let titles = Lazy::new(|s: &mut RenderSink<'_>| {
            s.render(crate::view! {
                @if let Some(heading) = heading_ref {
                    <h2 class={heading_class}>
                        @if let Some(icon) = icon_ref {
                            <span class="kxed-widget-heading-icon" aria-hidden="true">{PreEscaped(icon)}</span>
                        }
                        {heading}
                    </h2>
                }
                @if let Some(description) = desc_ref {
                    <p class={desc_class}>{description}</p>
                }
            });
        });
        // 标题与说明包成一列，extra 才能对着两行一起居中。
        let stacked = desc_ref.is_some() && has_extra;
        sink.render(crate::view! {
            <div class={header_class}>
                @if stacked {
                    <div class="kxed-widget-titles">{&titles}</div>
                } else {
                    {&titles}
                }
                @if has_extra {
                    <div class="kxed-widget-extra">{extra_ref}</div>
                }
            </div>
        });
    }
}
