//! 二级导航：一条页面内的横向导航，渲染在内容区顶部。
//! 它复用 `NavigationItem` 的激活判定，但不参与侧栏的分组、嵌套与授权裁剪，因为它出现时用户已经进到某一页，可达性在路由那一层判过了。

use super::hook_slots::wrap_page;
use super::navigation::NavigationItem;
#[cfg(feature = "fly")]
use super::navigation::normalize_path;
use crate::hooks::PageHook;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, push_style, view};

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

    /// 当前地址正好是某个页签时的页签名；页签下的详情、编辑页返回 `None`。
    #[cfg(feature = "fly")]
    pub(crate) fn current_label(&self) -> Option<String> {
        let current = normalize_path(&self.current_path);
        let item = self
            .items
            .iter()
            .find(|item| normalize_path(item.url_path()) == current)?;
        Some(item.label.get(&ClosureCtx::empty()))
    }

    pub fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if self.items.is_empty() {
            return;
        }
        let label = self
            .label
            .as_ref()
            .map_or_else(|| ctx.sdui("sdui-subnav"), |label| label.get(ctx));
        wrap_page(
            ctx,
            PageHook::SubNavigationBefore,
            PageHook::SubNavigationAfter,
            sink,
            |sink| {
                let attrs = AttrBag::new()
                    .class(ElementKind::SUB_NAVIGATION.default_classes())
                    .aria("label", label)
                    .data("kxed-subnav-position", self.position.as_str());
                view! {
                    <nav ..&attrs>
                        {Lazy::new(|s| {
                            for item in &self.items {
                                self.render_entry(item, ctx, s);
                            }
                        })}
                    </nav>
                }
                .render_to(sink);
                push_style(sink, crate::sdui::style!(file: "assets/panel-page-nav.css"));
            },
        );
    }

    fn render_entry(&self, item: &NavigationItem, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if !item.visible.get(ctx) {
            return;
        }
        let text = item.label.get(ctx);
        let text_ref = text.as_str();
        let icon = item.icon.as_ref().map(|i| i.get(ctx));
        let icon_ref = icon.as_ref();
        let url = item.url_path();
        let item_class = ElementKind::SUB_NAV_ITEM.default_classes();
        let content = Lazy::new(|s: &mut RenderSink<'_>| {
            if let Some(icon) = icon_ref {
                view! {
                    <span class="kxed-sub-nav-icon" aria-hidden="true">{icon}</span>
                }
                .render_to(s);
            }
            view! {
                {text_ref}
            }
            .render_to(s);
            if let Some(badge) = &item.badge {
                badge.render_inline(ctx, s);
            }
        });
        if url.is_empty() || !crate::sdui::url::is_safe_href(url) {
            view! {
                <span class={item_class}>{content}</span>
            }
            .render_to(sink);
            return;
        }
        let mut attrs = AttrBag::new().class(item_class).attr("href", url);
        if item.new_tab {
            attrs = attrs
                .attr("target", "_blank")
                .attr("rel", "noopener noreferrer");
        }
        if !item.external {
            attrs = attrs.data("livecell-navigate", "");
        }
        if item.is_active(&self.current_path) {
            attrs = attrs.aria("current", "page").data("kxed-active", "true");
        }
        view! {
            <a ..&attrs>{content}</a>
        }
        .render_to(sink);
    }
}
