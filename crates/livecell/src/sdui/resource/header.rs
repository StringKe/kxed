//! `ResourcePage` 页头渲染：支持整块替换/隐藏，默认渲染主标题、状态标记、副标题、次要元信息与页头动作。

use super::ResourcePage;
use crate::hooks::{HookPayload, PageHook};
use crate::sdui::overlay::help_mark;
use crate::sdui::schema::{ElementKind, PositionDefault};
use crate::sdui::{
    HtmlBuffer, Lazy, PreEscaped, RenderCtx, RenderSink, RenderSsr, SchemaRender, view,
};

impl ResourcePage {
    pub(super) fn render_header(&self, ctx: &RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        ctx.render_hook_to(PageHook::HeaderBefore, HookPayload::Page, sink);
        if let Some(override_slot) = &self.header_override {
            if let Some(slot) = override_slot {
                let c = super::closure_ctx(ctx).with_render_ctx(ctx);
                slot.render(&c, sink);
            }
            ctx.render_hook_to(PageHook::HeaderAfter, HookPayload::Page, sink);
            return;
        }
        let mut before_buf = HtmlBuffer::new();
        let has_before = {
            let mut hook_sink = RenderSink::new(&mut before_buf, sink.assets);
            ctx.render_hook_to(
                PageHook::HeaderActionsBefore,
                HookPayload::Page,
                &mut hook_sink,
            )
        };
        let mut after_buf = HtmlBuffer::new();
        let has_after = {
            let mut hook_sink = RenderSink::new(&mut after_buf, sink.assets);
            ctx.render_hook_to(
                PageHook::HeaderActionsAfter,
                HookPayload::Page,
                &mut hook_sink,
            )
        };
        let before_html = before_buf.into_string();
        let after_html = after_buf.into_string();
        let before_ref = before_html.as_str();
        let after_ref = after_html.as_str();
        let show_actions = !self.actions.is_empty() || has_before || has_after;
        let header_class = ElementKind::RESOURCE_PAGE_HEADER.default_classes();
        let headings_class = ElementKind::RESOURCE_PAGE_HEADINGS.default_classes();
        let heading_class = ElementKind::RESOURCE_PAGE_HEADING.default_classes();
        let status_class = ElementKind::RESOURCE_PAGE_STATUS.default_classes();
        let subheading_class = ElementKind::RESOURCE_PAGE_SUBHEADING.default_classes();
        let meta_class = ElementKind::RESOURCE_PAGE_META.default_classes();
        let actions_class = ElementKind::RESOURCE_PAGE_ACTIONS.default_classes();
        let heading = self.heading.as_str();
        let subheading = self.subheading.as_deref();
        let has_meta = !self.meta.is_empty();
        if self.embedded && !show_actions && !has_meta && subheading.is_none() {
            ctx.render_hook_to(PageHook::HeaderAfter, HookPayload::Page, sink);
            return;
        }
        view! {
            <header class={header_class}>
                @if !self.embedded {
                    <div class={headings_class}>
                        @if let Some(help) = &self.help {
                            <div class="kxed-resource-page-title">
                                <h1 class={heading_class}>{heading}</h1>
                                {Lazy::new(|s| {
                                    let c = super::closure_ctx(ctx).with_render_ctx(ctx);
                                    help_mark(help.clone(), "page-help".to_string(), &c)
                                        .render_with_context(&c, s);
                                })}
                            </div>
                        } else {
                            <h1 class={heading_class}>{heading}</h1>
                        }
                        @if let Some(status) = &self.status {
                            <div class={status_class}>
                                {ctx.render_ref(status)}
                            </div>
                        }
                        @if let Some(subheading) = subheading {
                            <p class={subheading_class}>{subheading}</p>
                        }
                        @if let Some(trail) = &self.trail {
                            <p class={subheading_class}>{ctx.render_ref(trail)}</p>
                        }
                    </div>
                }
                // 页签面板里标题由页签承担，说明文字仍留在左侧，与右侧主操作同一行。
                @if self.embedded {
                    @if let Some(subheading) = subheading {
                        <div class={headings_class}>
                            <p class={subheading_class}>{subheading}</p>
                        </div>
                    }
                }
                @if has_meta {
                    <p class={meta_class}>
                        @for text in &self.meta {
                            <span>{text.as_str()}</span>
                        }
                    </p>
                }
                @if show_actions {
                    <div class={actions_class}>
                        {PreEscaped(before_ref)}
                        {Lazy::new(|s| {
                            let actions_ctx = super::closure_ctx(ctx)
                                .with_render_ctx(ctx)
                                .at_position(PositionDefault::PAGE_HEADER);
                            for action in &self.actions {
                                action.render(&actions_ctx, s);
                            }
                        })}
                        {PreEscaped(after_ref)}
                    </div>
                }
            </header>
        }
        .render_to(sink);
        ctx.render_hook_to(PageHook::HeaderAfter, HookPayload::Page, sink);
    }
}
