//! Shell 与通用 Page 渲染钩子消费辅助：统一封装 `ClosureCtx` 上的零开销槽位求值、
//! 三套页头共享渲染与跨布局 `<footer>` 装配，保护核心布局文件不超过 350 行。

use crate::hooks::{HookPayload, PageHook, ShellHook};
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{Html, HtmlDiv, HtmlFooter, HtmlHeader, RenderCtx, ToHtml};

pub(crate) fn shell_hook(ctx: &ClosureCtx<'_>, hook: ShellHook) -> Option<Html> {
    ctx.render_ctx()?.render_hook_html(hook, HookPayload::Shell)
}

pub(crate) fn page_hook(ctx: &ClosureCtx<'_>, hook: PageHook) -> Option<Html> {
    ctx.render_ctx()?.render_hook_html(hook, HookPayload::Page)
}

pub(crate) fn has_inner_page(ctx: &ClosureCtx<'_>) -> bool {
    ctx.render_ctx()
        .and_then(RenderCtx::hook_runtime)
        .is_some_and(|runtime| runtime.ambient().has_inner_page)
}

pub(crate) fn wrap_opt(before: Option<Html>, inner: Html, after: Option<Html>) -> Html {
    if before.is_none() && after.is_none() {
        return inner;
    }
    let mut parts = Vec::with_capacity(3);
    if let Some(html) = before {
        parts.push(html);
    }
    parts.push(inner);
    if let Some(html) = after {
        parts.push(html);
    }
    Html::fragment(parts)
}

pub(crate) fn wrap_shell(
    ctx: &ClosureCtx<'_>,
    before: ShellHook,
    inner: Html,
    after: ShellHook,
) -> Html {
    wrap_opt(shell_hook(ctx, before), inner, shell_hook(ctx, after))
}

pub(crate) fn wrap_page(
    ctx: &ClosureCtx<'_>,
    before: PageHook,
    inner: Html,
    after: PageHook,
) -> Html {
    wrap_opt(page_hook(ctx, before), inner, page_hook(ctx, after))
}

pub(crate) fn wrap_brand_in_topbar(ctx: &ClosureCtx<'_>, brand: Html) -> Html {
    wrap_shell(
        ctx,
        ShellHook::TopbarLogoBefore,
        brand,
        ShellHook::TopbarLogoAfter,
    )
}

pub(crate) fn wrap_brand_in_sidebar(ctx: &ClosureCtx<'_>, brand: Html) -> Html {
    wrap_shell(
        ctx,
        ShellHook::SidebarLogoBefore,
        brand,
        ShellHook::SidebarLogoAfter,
    )
}

/// 三套页头（`PageLayout::page_heading_html`、`PageHeader`、`ResourcePage::header`）共用的渲染入口：
/// 放开空 `actions` 守卫（`actions` / `before` / `after` 任一非空即输出动作区容器），并包裹 `HeaderBefore` / `HeaderAfter`。
pub(crate) fn render_page_header_with_hooks(
    ctx: &ClosureCtx<'_>,
    titles: Html,
    actions: Html,
) -> Html {
    let actions_before = page_hook(ctx, PageHook::HeaderActionsBefore);
    let actions_after = page_hook(ctx, PageHook::HeaderActionsAfter);
    let has_actions = !actions.__rendered().is_empty();
    let mut header = HtmlHeader::new()
        .class(ElementKind::PANEL_HEADER.default_classes())
        .child(titles);
    if has_actions || actions_before.is_some() || actions_after.is_some() {
        let mut bar = HtmlDiv::new().class(ElementKind::PANEL_HEADER_ACTIONS.default_classes());
        if let Some(before) = actions_before {
            bar = bar.child(before);
        }
        if has_actions {
            bar = bar.child(actions);
        }
        if let Some(after) = actions_after {
            bar = bar.child(after);
        }
        header = header.child(bar.to_html());
    }
    wrap_page(
        ctx,
        PageHook::HeaderBefore,
        header.to_html(),
        PageHook::HeaderAfter,
    )
}

/// 在 `<main>` 之外统一渲染语义 `<footer class="kxed-page-footer">`（`PageLayout` / `AppLayout` / `PanelLayout` 共用）。
pub(crate) fn render_footer_with_hooks(ctx: &ClosureCtx<'_>, explicit: Html) -> Option<Html> {
    let hook_footer = shell_hook(ctx, ShellHook::Footer);
    let has_explicit = !explicit.__rendered().is_empty();
    if !has_explicit && hook_footer.is_none() {
        return None;
    }
    let mut inner = HtmlDiv::new().class("kxed-page-footer-inner");
    if has_explicit {
        inner = inner.child(explicit);
    }
    if let Some(hook_html) = hook_footer {
        inner = inner.child(hook_html);
    }
    Some(
        HtmlFooter::new()
            .class("kxed-page-footer")
            .child(inner.to_html())
            .to_html(),
    )
}
