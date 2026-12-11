//! 顶栏与多标签页栏：顶栏容器与右侧工具区直接委托给 `AppLayout::render_topbar`，这里只按 `NavigationMode` 组织折叠键、面包屑与横排导航。

use super::render::SIDEBAR_ID;
use super::PanelLayout;
use crate::sdui::panel::hook_slots::wrap_brand_in_topbar;
use crate::sdui::panel::navigation::render_top_navigation;
use crate::sdui::panel::tabs_bar::TabsBar;
use crate::sdui::panel::NavigationMode;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{Html, HtmlButton, HtmlDiv, HtmlSpan, ToHtml};

impl PanelLayout {
    pub(super) fn topbar_html(&self, ctx: &ClosureCtx<'_>, drawer: bool) -> Html {
        let leading = if drawer {
            self.toggle(ctx)
        } else {
            Html::default()
        };
        if self.mode == NavigationMode::Side {
            let mut trailing = Vec::new();
            // 窄屏侧栏收进抽屉，顶栏左端补一个只有 logo 的品牌位，桌面上由 CSS 隐藏。
            if let Some(brand) = self.app.page.brand.as_ref().filter(|_| drawer) {
                trailing.push(
                    HtmlDiv::new()
                        .class(ElementKind::PANEL_TOPBAR_BRAND.default_classes())
                        .child(wrap_brand_in_topbar(
                            ctx,
                            brand.clone().hidden_name().render_with_context(ctx),
                        ))
                        .to_html(),
                );
            }
            let crumb = self.breadcrumb.render_with_context(ctx);
            if !crumb.__rendered().is_empty() {
                trailing.push(crumb);
            }
            self.app
                .render_topbar(ctx, leading, None, Html::fragment(trailing), None, false)
        } else {
            let nav =
                render_top_navigation(&self.navigation, ctx, &self.navigation_name(ctx), self.mode);
            let switcher = self
                .app_switcher
                .as_ref()
                .map(|slot| slot.get(ctx))
                .filter(|html| !html.__rendered().is_empty());
            self.app
                .render_topbar(ctx, leading, switcher, Html::default(), Some(nav), true)
        }
    }

    fn toggle(&self, ctx: &ClosureCtx<'_>) -> Html {
        let expanded = (self.default_sidebar_state() == "open").to_string();
        HtmlButton::new()
            .class(ElementKind::PANEL_TOGGLE.default_classes())
            .r#type("button")
            .aria("label", self.toggle_label.get(ctx))
            .aria("controls", SIDEBAR_ID)
            .aria("expanded", expanded)
            .attr("x-ref", "toggle")
            .attr("x-bind:aria-expanded", "sidebar")
            .attr("x-on:click", "toggle()")
            .child(
                HtmlSpan::new()
                    .class(ElementKind::PANEL_TOGGLE_ICON.default_classes())
                    .aria("hidden", "true")
                    .child(crate::sdui::icons::menu())
                    .to_html(),
            )
            .to_html()
    }

    /// 标签标题依次取 `tab_title`、页头标题、面包屑末段与导航激活分支的末段，都没有时由浏览器用地址代替。
    pub(super) fn tabs_html(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        let scope = self.tabs_bar.as_ref()?;
        let title = self
            .tab_title
            .as_ref()
            .or(self.app.page.heading.as_ref())
            .map(|title| title.get(ctx))
            .or_else(|| {
                self.breadcrumb
                    .items()
                    .last()
                    .map(|item| item.label_text(ctx))
            })
            .or_else(|| {
                self.navigation
                    .active_trail()
                    .last()
                    .map(|item| item.label_text(ctx))
            })
            .unwrap_or_default();
        let storage_key = if scope.is_empty() {
            Self::TABS_STORAGE_KEY.to_owned()
        } else {
            format!("{}:{scope}", Self::TABS_STORAGE_KEY)
        };
        let home = self
            .navigation
            .first_item(ctx)
            .map(|item| (item.url_path(), item.label_text(ctx)));
        let bar = TabsBar {
            storage_key,
            path: self.navigation.current_path(),
            title,
            home,
        };
        Some(bar.render(ctx))
    }
}
