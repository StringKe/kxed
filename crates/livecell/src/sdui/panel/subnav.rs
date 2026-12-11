//! 二级导航：一条页面内的横向导航，渲染在内容区顶部。
//! 它复用 `NavigationItem` 的激活判定，但不参与侧栏的分组、嵌套与授权裁剪，因为它出现时用户已经进到某一页，可达性在路由那一层判过了。

use super::hook_slots::wrap_page;
use super::navigation::NavigationItem;
use crate::hooks::PageHook;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::{Html, HtmlA, HtmlNav, HtmlSpan, ToHtml};

/// 二级导航摆放位置：内容区顶部横排或左侧子侧栏。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SubNavigationPosition {
    #[default]
    Top,
    Sidebar,
}

impl SubNavigationPosition {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Sidebar => "sidebar",
        }
    }
}

#[derive(Clone)]
pub struct SubNavigation {
    current_path: String,
    label: Option<Closure<String>>,
    position: SubNavigationPosition,
    items: Vec<NavigationItem>,
}

impl SubNavigation {
    /// `current_path` 通常来自 `MountCtx::path()`，也可以直接取 `ResolvedNavigation::current_path()`，两者是同一个规范化结果。
    pub fn make(current_path: impl Into<String>) -> Self {
        Self {
            current_path: current_path.into(),
            label: None,
            position: SubNavigationPosition::Top,
            items: Vec::new(),
        }
    }

    pub fn position(mut self, position: SubNavigationPosition) -> Self {
        self.position = position;
        self
    }

    pub const fn current_position(&self) -> SubNavigationPosition {
        self.position
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn item(mut self, item: NavigationItem) -> Self {
        self.items.push(item);
        self
    }

    pub fn items(mut self, items: impl IntoIterator<Item = NavigationItem>) -> Self {
        self.items.extend(items);
        self
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        if self.items.is_empty() {
            return Html::default();
        }
        let label = self
            .label
            .as_ref()
            .map_or_else(|| ctx.sdui("sdui-subnav"), |label| label.get(ctx));
        let mut nav = HtmlNav::new()
            .class(ElementKind::SUB_NAVIGATION.default_classes())
            .aria("label", label)
            .data("kxed-subnav-position", self.position.as_str());
        nav = nav.children(self.items.iter().map(|item| self.entry(item, ctx)));
        let nav = nav
            .to_html()
            .style(crate::sdui::style!(file: "assets/panel-page-nav.css"));
        wrap_page(
            ctx,
            PageHook::SubNavigationBefore,
            nav,
            PageHook::SubNavigationAfter,
        )
    }

    fn entry(&self, item: &NavigationItem, ctx: &ClosureCtx<'_>) -> Html {
        if !item.visible.get(ctx) {
            return Html::default();
        }
        let text = Html::text(&item.label.get(ctx));
        let url = item.url_path();
        if url.is_empty() || !crate::sdui::url::is_safe_href(url) {
            return HtmlSpan::new()
                .class(ElementKind::SUB_NAV_ITEM.default_classes())
                .child(text)
                .to_html();
        }
        let mut link = HtmlA::new()
            .class(ElementKind::SUB_NAV_ITEM.default_classes())
            .href(url)
            .data("livecell-navigate", "")
            .child(text);
        if item.is_active(&self.current_path) {
            link = link.aria("current", "page").data("kxed-active", "true");
        }
        link.to_html()
    }
}
