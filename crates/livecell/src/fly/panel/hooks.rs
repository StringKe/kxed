//! Panel 壳层通用渲染 Hook（对标 Filament `PanelsRenderHook`），覆盖所有经 Panel 渲染的后台页、资源页与运维页。

use crate::sdui::{Html, Viewer};
use std::sync::Arc;

/// Panel 壳层标准插槽位置。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelRenderHook {
    /// 顶栏右侧动作区（账户菜单旁）。
    TopbarEnd,
    /// 左侧边栏底部。
    SidebarEnd,
    /// 主内容区正文之前（面包屑下方、页面正文上方，常用于全局公告/维护横幅）。
    ContentBefore,
    /// 主内容区正文之后。
    ContentAfter,
    /// 页面最底部页脚区域。
    Footer,
}

/// 传给 [`PanelRenderHook`] 回调的只读渲染上下文。
#[derive(Clone, Copy, Debug)]
pub struct PanelHookCtx<'a> {
    viewer: Option<&'a Viewer>,
    panel_id: &'a str,
    locale: &'a str,
    return_to: &'a str,
}

impl<'a> PanelHookCtx<'a> {
    pub(crate) fn new(
        viewer: Option<&'a Viewer>,
        panel_id: &'a str,
        locale: &'a str,
        return_to: &'a str,
    ) -> Self {
        Self {
            viewer,
            panel_id,
            locale,
            return_to,
        }
    }

    /// 当前已认证访问者；未登录上下文为 `None`。
    pub fn viewer(&self) -> Option<&'a Viewer> {
        self.viewer
    }

    /// 当前 Panel 标识。
    pub fn panel_id(&self) -> &'a str {
        self.panel_id
    }

    /// 当前页面协商出的语言代码（如 `zh-CN`、`en`）。
    pub fn locale(&self) -> &'a str {
        self.locale
    }

    /// 当前页面路径与查询串。
    pub fn return_to(&self) -> &'a str {
        self.return_to
    }
}

pub type PanelRenderHookFn = Arc<dyn Fn(&PanelHookCtx<'_>) -> Option<Html> + Send + Sync>;

#[derive(Clone, Default)]
pub(in crate::fly::panel) struct PanelRenderHooks {
    entries: Vec<(PanelRenderHook, PanelRenderHookFn)>,
}

impl PanelRenderHooks {
    pub(in crate::fly::panel) fn push(
        &mut self,
        hook: PanelRenderHook,
        renderer: PanelRenderHookFn,
    ) {
        self.entries.push((hook, renderer));
    }

    pub(in crate::fly::panel) fn render_list(
        &self,
        hook: PanelRenderHook,
        ctx: &PanelHookCtx<'_>,
    ) -> Vec<Html> {
        self.entries
            .iter()
            .filter(|(registered, _)| *registered == hook)
            .filter_map(|(_, renderer)| renderer(ctx))
            .collect()
    }

    pub(in crate::fly::panel) fn render_fragment(
        &self,
        hook: PanelRenderHook,
        ctx: &PanelHookCtx<'_>,
    ) -> Option<Html> {
        let items = self.render_list(hook, ctx);
        if items.is_empty() {
            None
        } else {
            Some(Html::fragment(items))
        }
    }

    pub(in crate::fly::panel) fn wrap_content(
        &self,
        ctx: &PanelHookCtx<'_>,
        content: Html,
    ) -> Html {
        let before = self.render_fragment(PanelRenderHook::ContentBefore, ctx);
        let after = self.render_fragment(PanelRenderHook::ContentAfter, ctx);
        let footer = self.render_fragment(PanelRenderHook::Footer, ctx);
        if before.is_none() && after.is_none() && footer.is_none() {
            return content;
        }
        let mut parts = Vec::with_capacity(4);
        if let Some(h) = before {
            parts.push(h);
        }
        parts.push(content);
        if let Some(h) = after {
            parts.push(h);
        }
        if let Some(h) = footer {
            parts.push(h);
        }
        Html::fragment(parts)
    }
}
