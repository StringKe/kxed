//! 顶栏与多标签页栏。Side 的顶栏在主列里，放折叠键与面包屑；Top 与 Mix 的顶栏横跨整行，从左到右是折叠键、品牌位、横排导航与右侧工具区。

use super::render::{slots, SIDEBAR_ID};
use super::PanelLayout;
use crate::sdui::panel::navigation::render_top_navigation;
use crate::sdui::panel::tabs_bar::TabsBar;
use crate::sdui::panel::NavigationMode;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{Html, HtmlButton, HtmlDiv, HtmlHeader, HtmlSpan, ToHtml};

/// 顶栏图标与主题切换同一套线框：24 网格、2px 线宽、随字号缩放。
const MENU_ICON: &str = "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M4 6h16M4 12h16M4 18h16\"/></svg>";
pub(super) const CLOSE_ICON: &str = "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M18 6L6 18M6 6l12 12\"/></svg>";

impl PanelLayout {
    pub(super) fn topbar_html(&self, ctx: &ClosureCtx<'_>, drawer: bool) -> Html {
        let mut start = HtmlDiv::new().class(ElementKind::PANEL_TOPBAR_START.default_classes());
        if drawer {
            start = start.child(self.toggle(ctx));
        }
        let mut header = HtmlHeader::new().class(ElementKind::PANEL_TOPBAR.default_classes());
        if self.mode == NavigationMode::Side {
            // 窄屏侧栏收进抽屉，顶栏左端补一个只有 logo 的品牌位，桌面上由 CSS 隐藏。
            if let Some(brand) = self.brand.as_ref().filter(|_| drawer) {
                start = start.child(
                    HtmlDiv::new()
                        .class(ElementKind::PANEL_TOPBAR_BRAND.default_classes())
                        .child(brand.clone().hidden_name().render_with_context(ctx))
                        .to_html(),
                );
            }
            start = start
                .child(self.breadcrumb.render_with_context(ctx))
                .child(slots(&self.topbar_start, ctx));
            header = header.child(start.to_html());
        } else {
            if let Some(brand) = &self.brand {
                start = start.child(brand.render_with_context(ctx));
            }
            start = start.child(slots(&self.topbar_start, ctx));
            let nav =
                render_top_navigation(&self.navigation, ctx, &self.navigation_name(ctx), self.mode);
            header = header.child(start.to_html()).child(nav);
        }
        let mut end = HtmlDiv::new()
            .class(ElementKind::PANEL_TOPBAR_END.default_classes())
            .child(slots(&self.topbar_end, ctx));
        if let Some(switch) = &self.theme_switch {
            end = end.child(switch.render_with_context(ctx));
        }
        header.child(end.to_html()).to_html()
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
                    .child(Html::dangerously_from_raw(MENU_ICON))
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
            .or(self.heading.as_ref())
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
