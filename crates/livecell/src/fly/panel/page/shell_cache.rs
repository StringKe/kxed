//! 面板外壳（侧栏、顶栏、搜索、通知收件箱）渲染缓存：内层表单/弹窗/表格交互不变时复用上次渲染好的外壳片段。

use crate::fly::panel::hook_runtime::RenderedFragment;
use crate::sdui::RenderCtx;
use kxed_view::RenderSsr;

pub(super) const SHELL_CONTENT_SLOT: &str = "<!--kxed-panel-shell-content-slot-->";

#[derive(Clone, PartialEq, Eq)]
pub(super) struct ShellCacheKey {
    pub(super) epoch: u64,
    pub(super) locale: String,
    pub(super) tab_title: Option<String>,
    pub(super) breadcrumb: Vec<(String, Option<String>)>,
    pub(super) status: Option<u16>,
    pub(super) has_inner: bool,
    pub(super) viewer_subject: Option<String>,
    pub(super) viewer_tenant: Option<String>,
    pub(super) impersonating: bool,
}

impl ShellCacheKey {
    pub(super) fn from_ctx(
        epoch: u64,
        ctx: &RenderCtx<'_>,
        tab_title: Option<String>,
        breadcrumb: Vec<(String, Option<String>)>,
        status: Option<u16>,
        has_inner: bool,
    ) -> Self {
        Self {
            epoch,
            locale: ctx.locale().as_str().to_owned(),
            tab_title,
            breadcrumb,
            status,
            has_inner,
            viewer_subject: ctx.viewer().and_then(|v| v.subject()).map(str::to_owned),
            viewer_tenant: ctx.viewer().and_then(|v| v.tenant()).map(str::to_owned),
            impersonating: ctx.viewer().and_then(|v| v.impersonator()).is_some(),
        }
    }
}

pub(super) struct CachedShell {
    pub(super) key: ShellCacheKey,
    pub(super) prefix: String,
    pub(super) suffix: String,
    pub(super) assets: kxed_view::Assets,
}

impl super::PanelPage {
    pub(super) fn bump_shell_epoch(&mut self) {
        self.shell_epoch = self.shell_epoch.wrapping_add(1);
        if let Ok(mut guard) = self.shell_cache.lock() {
            *guard = None;
        }
    }

    pub(super) fn try_render_cached_shell(
        &self,
        key: &ShellCacheKey,
        content: &RenderedFragment,
        sink: &mut crate::sdui::RenderSink<'_>,
    ) -> bool {
        if let Ok(guard) = self.shell_cache.lock()
            && let Some(cached) = guard.as_ref()
            && cached.key == *key
        {
            sink.buf.push_raw(&cached.prefix);
            content.render_to(sink);
            sink.buf.push_raw(&cached.suffix);
            sink.merge_assets(&cached.assets);
            return true;
        }
        false
    }

    pub(super) fn store_shell_cache(
        &self,
        key: Option<ShellCacheKey>,
        shell_html: &str,
        shell_assets: kxed_view::Assets,
        content: &RenderedFragment,
        sink: &mut crate::sdui::RenderSink<'_>,
    ) {
        if let Some((prefix, suffix)) = shell_html.split_once(SHELL_CONTENT_SLOT) {
            sink.buf.push_raw(prefix);
            content.render_to(sink);
            sink.buf.push_raw(suffix);
            sink.merge_assets(&shell_assets);
            if let Some(key) = key
                && let Ok(mut guard) = self.shell_cache.lock()
            {
                *guard = Some(CachedShell {
                    key,
                    prefix: prefix.to_owned(),
                    suffix: suffix.to_owned(),
                    assets: shell_assets,
                });
            }
        } else {
            sink.buf.push_raw(shell_html);
            sink.merge_assets(&shell_assets);
        }
    }

    pub(super) fn build_shell_cache_key(
        &self,
        ctx: &RenderCtx<'_>,
        tab_title: Option<String>,
        breadcrumb: &crate::sdui::Breadcrumb,
        status: Option<u16>,
    ) -> Option<ShellCacheKey> {
        if !self.shared.topbar_items.is_empty() {
            return None;
        }
        let crumb_ctx = crate::sdui::resource::closure_ctx(ctx).with_render_ctx(ctx);
        let crumbs = breadcrumb
            .items()
            .iter()
            .map(|item| (item.label_text(&crumb_ctx), item.url().map(str::to_owned)))
            .collect();
        Some(ShellCacheKey::from_ctx(
            self.shell_epoch,
            ctx,
            tab_title,
            crumbs,
            status,
            self.inner.is_some(),
        ))
    }
}
