//! Shell 与通用 Page 渲染钩子消费辅助：统一封装 `ClosureCtx` 上的零开销槽位求值、
//! 三套页头共享渲染与跨布局 `<footer>` 装配，保护核心布局文件不超过 350 行。

use crate::hooks::{HookPayload, PageHook, ShellHook};
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{render_with_assets, RenderCtx, RenderSink, RenderSsr};

pub(crate) fn render_shell_hook(
    ctx: &ClosureCtx<'_>,
    hook: ShellHook,
    sink: &mut RenderSink<'_>,
) -> bool {
    ctx.render_ctx()
        .is_some_and(|rc| rc.render_hook_to(hook, HookPayload::Shell, sink))
}

pub(crate) fn render_page_hook(
    ctx: &ClosureCtx<'_>,
    hook: PageHook,
    sink: &mut RenderSink<'_>,
) -> bool {
    ctx.render_ctx()
        .is_some_and(|rc| rc.render_hook_to(hook, HookPayload::Page, sink))
}

pub(crate) fn shell_hook_string(
    ctx: &ClosureCtx<'_>,
    hook: ShellHook,
) -> Option<(String, crate::kxed_view::Assets)> {
    let (html, assets) = ctx.render_ctx()?.render_hook_string(hook, HookPayload::Shell);
    if html.is_empty() && assets.is_empty() {
        None
    } else {
        Some((html, assets))
    }
}

pub(crate) fn page_hook_string(
    ctx: &ClosureCtx<'_>,
    hook: PageHook,
) -> Option<(String, crate::kxed_view::Assets)> {
    let (html, assets) = ctx.render_ctx()?.render_hook_string(hook, HookPayload::Page);
    if html.is_empty() && assets.is_empty() {
        None
    } else {
        Some((html, assets))
    }
}

pub(crate) fn has_inner_page(ctx: &ClosureCtx<'_>) -> bool {
    ctx.render_ctx()
        .and_then(RenderCtx::hook_runtime)
        .is_some_and(|runtime| runtime.ambient().has_inner_page)
}

pub(crate) fn wrap_shell(
    ctx: &ClosureCtx<'_>,
    before: ShellHook,
    after: ShellHook,
    sink: &mut RenderSink<'_>,
    inner: impl FnOnce(&mut RenderSink<'_>),
) {
    render_shell_hook(ctx, before, sink);
    inner(sink);
    render_shell_hook(ctx, after, sink);
}

pub(crate) fn wrap_page(
    ctx: &ClosureCtx<'_>,
    before: PageHook,
    after: PageHook,
    sink: &mut RenderSink<'_>,
    inner: impl FnOnce(&mut RenderSink<'_>),
) {
    render_page_hook(ctx, before, sink);
    inner(sink);
    render_page_hook(ctx, after, sink);
}

pub(crate) fn wrap_brand_in_topbar(
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
    brand: impl FnOnce(&mut RenderSink<'_>),
) {
    wrap_shell(
        ctx,
        ShellHook::TopbarLogoBefore,
        ShellHook::TopbarLogoAfter,
        sink,
        brand,
    );
}

pub(crate) fn wrap_brand_in_sidebar(
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
    brand: impl FnOnce(&mut RenderSink<'_>),
) {
    wrap_shell(
        ctx,
        ShellHook::SidebarLogoBefore,
        ShellHook::SidebarLogoAfter,
        sink,
        brand,
    );
}

/// 三套页头（`PageLayout::page_heading_html`、`PageHeader`、`ResourcePage::header`）共用的渲染入口：
/// 放开空 `actions` 守卫（`actions` / `before` / `after` 任一非空即输出动作区容器），并包裹 `HeaderBefore` / `HeaderAfter`。
pub(crate) fn render_page_header_with_hooks(
    ctx: &ClosureCtx<'_>,
    titles: impl RenderSsr,
    actions: impl RenderSsr,
    sink: &mut RenderSink<'_>,
) {
    let actions_before = page_hook_string(ctx, PageHook::HeaderActionsBefore);
    let actions_after = page_hook_string(ctx, PageHook::HeaderActionsAfter);
    let (actions_html, actions_assets) = render_with_assets(|s| actions.render_to(s));
    let has_actions = !actions_html.is_empty();
    wrap_page(
        ctx,
        PageHook::HeaderBefore,
        PageHook::HeaderAfter,
        sink,
        |sink| {
            sink.buf.push_static("<header class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::PANEL_HEADER.default_classes());
            sink.buf.push_static("\">");
            titles.render_to(sink);
            if has_actions || actions_before.is_some() || actions_after.is_some() {
                sink.buf.push_static("<div class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::PANEL_HEADER_ACTIONS.default_classes());
                sink.buf.push_static("\">");
                if let Some((before_html, before_assets)) = actions_before {
                    sink.buf.push_raw(&before_html);
                    sink.assets.extend_assets(&before_assets);
                }
                if has_actions {
                    sink.buf.push_raw(&actions_html);
                    sink.assets.extend_assets(&actions_assets);
                }
                if let Some((after_html, after_assets)) = actions_after {
                    sink.buf.push_raw(&after_html);
                    sink.assets.extend_assets(&after_assets);
                }
                sink.buf.push_static("</div>");
            } else {
                sink.assets.extend_assets(&actions_assets);
            }
            sink.buf.push_static("</header>");
        },
    );
}

/// 在 `<main>` 之外统一渲染语义 `<footer class="kxed-page-footer">`（`PageLayout` / `AppLayout` / `PanelLayout` 共用）。
pub(crate) fn render_footer_with_hooks(
    ctx: &ClosureCtx<'_>,
    explicit: impl RenderSsr,
    sink: &mut RenderSink<'_>,
) {
    let hook_footer = shell_hook_string(ctx, ShellHook::Footer);
    let (explicit_html, explicit_assets) = render_with_assets(|s| explicit.render_to(s));
    let has_explicit = !explicit_html.is_empty();
    if !has_explicit && hook_footer.is_none() {
        sink.assets.extend_assets(&explicit_assets);
        return;
    }
    sink.buf
        .push_static("<footer class=\"kxed-page-footer\"><div class=\"kxed-page-footer-inner\">");
    if has_explicit {
        sink.buf.push_raw(&explicit_html);
    }
    sink.assets.extend_assets(&explicit_assets);
    if let Some((hook_html, hook_assets)) = hook_footer {
        sink.buf.push_raw(&hook_html);
        sink.assets.extend_assets(&hook_assets);
    }
    sink.buf.push_static("</div></footer>");
}
