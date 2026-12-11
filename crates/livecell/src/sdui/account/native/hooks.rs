//! `AccountPage` 与 `AccountForm` 的统一 RenderHook 辅助层：透传 `RenderCtx` 到 `SimplePage`、
//! 渲染 8 个 `AccountHook` 槽位，并在静态文档渲染时构造 `DocumentHookMeta`。

use crate::document::DocumentHookMeta;
use crate::hooks::{AccountHook, HookPayload};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{Html, HtmlP, RenderCtx, SimplePage, ToHtml};

/// 供账户页与主表单消费的轻量 Hook 视图（Copy）。
#[derive(Clone, Copy)]
pub(super) struct AccountHookView<'a> {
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

pub(super) fn render_slot(view: Option<AccountHookView<'_>>, slot: AccountHook) -> Vec<Html> {
    match view {
        Some(view) => view.ctx.render_hook(slot, view.payload),
        None => Vec::new(),
    }
}

pub(super) fn wrap_slot(before: Vec<Html>, center: Html, after: Vec<Html>) -> Html {
    if before.is_empty() && after.is_empty() {
        return center;
    }
    let mut parts = Vec::with_capacity(before.len() + 1 + after.len());
    parts.extend(before);
    parts.push(center);
    parts.extend(after);
    Html::fragment(parts)
}

pub(super) fn render_single_page(page: SimplePage, ctx: Option<&RenderCtx<'_>>) -> Html {
    match ctx {
        Some(render_ctx) => {
            let closure = ClosureCtx::empty()
                .with_page_language(*render_ctx)
                .with_render_ctx(render_ctx);
            page.render_with_context(&closure)
        }
        None => page.render(),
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

pub(super) fn feedback_html(feedback: Option<(String, bool)>) -> Option<Html> {
    feedback.map(|(message, error)| {
        HtmlP::new()
            .class(if error {
                "kxed-account-error"
            } else {
                "kxed-account-notice"
            })
            .attr("role", if error { "alert" } else { "status" })
            .child(Html::text(&message))
            .to_html()
    })
}

/// 单表单页的居中面板：登录与两步验证。
pub(super) fn single_page(
    heading: Option<&str>,
    subheading: Option<String>,
    brand: Option<Html>,
    feedback: Option<Html>,
) -> SimplePage {
    let mut page = SimplePage::make();
    if let Some(heading) = heading {
        page = page.heading(heading.to_owned());
    }
    if let Some(brand) = brand {
        page = page.brand(brand);
    }
    if let Some(subheading) = subheading {
        page = page.subheading(subheading);
    }
    page.children(feedback)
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
