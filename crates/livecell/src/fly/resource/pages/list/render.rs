//! 列表页渲染组装：按 `PageSlots` 与全局 `RenderHookRegistry` 拼接页头、摘要、列表、侧栏与页脚。

use super::ListPage;
use crate::fly::resource::{ResourceContract, hook_bridge, page_slots, render_secret_reveal};
use crate::hooks::HookResourcePageKind;
use crate::sdui::{Lazy, RenderCtx, RenderSsr, SchemaRender};

impl<R: ResourceContract> ListPage<R> {
    pub(super) fn render_list<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        Lazy::new(move |sink| {
            let slug = hook_bridge::resource_slug::<R>();
            let kind = HookResourcePageKind::List;
            let ctx = match &self.error {
                Some(error) => hook_bridge::error_ctx(ctx, &slug, kind, error.page_status()),
                None => hook_bridge::resource_ctx(ctx, &slug, kind, None),
            };
            let slots = self.error.is_none().then(|| {
                page_slots::resolve_page_slots(
                    ctx,
                    None,
                    self.access,
                    |slot_ctx| self.resource.list_slots(slot_ctx),
                    self.slots.as_ref(),
                )
            });
            let header_in_toolbar = self.header_in_toolbar(slots.as_ref());
            let body = Lazy::new(|s| {
                let default_body = || ctx.render(self.body(header_in_toolbar));
                if self.error.is_some() {
                    hook_bridge::wrap_error_body(&ctx, default_body, s);
                    return;
                }
                render_secret_reveal(&ctx, self.revealed_secret.as_ref(), s);
                self.feedback.render(&ctx, s);
                let render_default = |content_sink: &mut crate::RenderSink<'_>| {
                    hook_bridge::render_list_body(
                        &ctx,
                        self.render_header_widgets(ctx),
                        default_body,
                        content_sink,
                    );
                };
                if let Some(slots) = &slots {
                    slots.render_content(&ctx, render_default, s);
                } else {
                    render_default(s);
                }
            });
            let chrome = self.chrome(header_in_toolbar);
            let chrome = match &slots {
                Some(slots) => slots.apply_to_page(chrome),
                None => chrome,
            };
            sink.render(chrome.render(ctx, body));
        })
    }
}
