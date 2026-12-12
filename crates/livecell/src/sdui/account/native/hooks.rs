//! `AccountPage` 与 `AccountForm` 的统一 RenderHook 辅助层：透传 `RenderCtx` 到 `SimplePage`、
//! 渲染 8 个 `AccountHook` 槽位，并在静态文档渲染时构造 `DocumentHookMeta`。

use crate::document::DocumentHookMeta;
use crate::hooks::{AccountHook, HookPayload};
use crate::sdui::schema::{ClosureCtx, SchemaComponent, SchemaNode};
use crate::sdui::{RenderCtx, RenderSink, RenderSsr, SimplePage};

/// 供账户页与主表单消费的轻量 Hook 视图（Copy）。
#[derive(Clone, Copy)]
pub(in crate::sdui::account) struct AccountHookView<'a> {
    pub(super) ctx: &'a RenderCtx<'a>,
    pub(super) payload: HookPayload<'a>,
}

impl<'a> AccountHookView<'a> {
    pub(super) const fn new(ctx: &'a RenderCtx<'a>, base: &'a str, csrf: &'a str) -> Self {
        Self {
            ctx,
            payload: HookPayload::Account { base, csrf },
        }
    }
}

pub(super) fn render_slot(
    view: Option<AccountHookView<'_>>,
    slot: AccountHook,
    sink: &mut RenderSink<'_>,
) {
    if let Some(view) = view {
        view.ctx.render_hook_to(slot, view.payload, sink);
    }
}

pub(super) struct AccountHookNode {
    pub(super) slot: AccountHook,
    pub(super) base: String,
    pub(super) csrf: String,
}

impl SchemaComponent for AccountHookNode {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if let Some(render_ctx) = ctx.render_ctx() {
            render_ctx.render_hook_to(
                self.slot,
                HookPayload::Account {
                    base: &self.base,
                    csrf: &self.csrf,
                },
                sink,
            );
        }
    }
}

pub(super) fn render_single_page(
    page: &SimplePage,
    ctx: Option<&RenderCtx<'_>>,
    sink: &mut RenderSink<'_>,
) {
    match ctx {
        Some(render_ctx) => {
            let closure = ClosureCtx::empty()
                .with_page_language(*render_ctx)
                .with_render_ctx(render_ctx);
            page.render_with_context(&closure, sink);
        }
        None => page.render(sink),
    }
}

pub(super) fn document_hook_meta(ctx: Option<&RenderCtx<'_>>) -> Option<DocumentHookMeta> {
    let render_ctx = ctx?;
    let ambient = render_ctx.hook_runtime()?.ambient();
    let mut meta = DocumentHookMeta::new(ambient.route_path)
        .with_layout(ambient.layout)
        .with_locale(render_ctx.locale().clone());
    if let Some(viewer) = render_ctx.viewer() {
        meta = meta.with_viewer(viewer.clone());
    }
    if let Some(panel_id) = ambient.panel_id {
        meta = meta.with_panel(panel_id);
    }
    if let Some(account_page) = ambient.account_page_kind {
        meta = meta.with_account_page(account_page);
    }
    if let Some(status) = ambient.status_code {
        meta = meta.with_status_code(status);
    }
    Some(meta)
}

pub(super) fn render_feedback(feedback: Option<&(String, bool)>, sink: &mut RenderSink<'_>) {
    let Some((message, error)) = feedback else {
        return;
    };
    sink.buf.push_static("<p class=\"");
    sink.buf.push_static(if *error {
        "kxed-account-error"
    } else {
        "kxed-account-notice"
    });
    sink.buf.push_static("\" role=\"");
    sink.buf
        .push_static(if *error { "alert" } else { "status" });
    sink.buf.push_static("\">");
    sink.buf.push_escaped(message);
    sink.buf.push_static("</p>");
}

pub(super) struct FeedbackNode {
    pub(super) message: String,
    pub(super) error: bool,
}

impl SchemaComponent for FeedbackNode {
    fn render_schema(&self, _ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        render_feedback(Some(&(self.message.clone(), self.error)), sink);
    }
}

/// 单表单页的居中面板：登录与两步验证。
pub(super) fn single_page(
    heading: Option<&str>,
    subheading: Option<String>,
    brand: Option<Box<dyn RenderSsr + Send + Sync>>,
    feedback: Option<(String, bool)>,
) -> SimplePage {
    let mut page = SimplePage::make();
    if let Some(heading) = heading {
        page = page.heading(heading.to_owned());
    }
    if let Some(brand) = brand {
        page = page.brand(SchemaNode::view(brand));
    }
    if let Some(subheading) = subheading {
        page = page.subheading(subheading);
    }
    if let Some((message, error)) = feedback {
        page = page.child(FeedbackNode { message, error });
    }
    page
}

pub(super) fn default_reveal_labels(lang: &str) -> (String, String) {
    let locale = crate::Locale::parse(lang).unwrap_or_default();
    let page = crate::sdui::i18n::Language::from(locale);
    let builtin = crate::sdui::i18n::builtin();
    (
        builtin.text(&page, "sdui-password-show"),
        builtin.text(&page, "sdui-password-hide"),
    )
}
