//! 顶栏与多标签页栏：顶栏容器与右侧工具区直接委托给 `AppLayout::render_topbar`，这里只按 `NavigationMode` 组织折叠键、面包屑与横排导航。

use super::render::SIDEBAR_ID;
use super::PanelLayout;
use crate::sdui::panel::hook_slots::wrap_brand_in_topbar;
use crate::sdui::panel::navigation::render_top_navigation;
use crate::sdui::panel::tabs_bar::TabsBar;
use crate::sdui::panel::NavigationMode;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{view, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr};

impl PanelLayout {
    pub(super) fn render_topbar(
        &self,
        ctx: &ClosureCtx<'_>,
        drawer: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let leading = Lazy(|s: &mut RenderSink<'_>| {
            if drawer {
                self.render_toggle(ctx, s);
            }
        });
        if self.mode == NavigationMode::Side {
            let trailing = Lazy(|s: &mut RenderSink<'_>| {
                // 窄屏侧栏收进抽屉，顶栏左端补一个只有 logo 的品牌位，桌面上由 CSS 隐藏。
                if let Some(brand) = self.app.page.brand.as_ref().filter(|_| drawer) {
                    let brand_class = ElementKind::PANEL_TOPBAR_BRAND.default_classes();
                    let hidden_brand = brand.clone().hidden_name();
                    view! {
                        <div class={brand_class}>
                            {Lazy::new(|inner| {
                                wrap_brand_in_topbar(ctx, inner, |b| {
                                    hidden_brand.render_with_context(ctx, b)
                                });
                            })}
                        </div>
                    }
                    .render_to(s);
                }
                self.breadcrumb.render_with_context(ctx, s);
            });
            self.app.render_topbar(
                ctx,
                leading,
                None,
                trailing,
                None::<PreEscaped<&'static str>>,
                false,
                sink,
            );
        } else {
            let nav_name = self.navigation_name(ctx);
            let center = Lazy(|s: &mut RenderSink<'_>| {
                render_top_navigation(&self.navigation, ctx, &nav_name, self.mode, s);
            });
            self.app.render_topbar(
                ctx,
                leading,
                self.app_switcher.as_ref(),
                PreEscaped(""),
                Some(center),
                true,
                sink,
            );
        }
    }

    fn render_toggle(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let expanded = (self.default_sidebar_state() == "open").to_string();
        let attrs = AttrBag::new()
            .class(ElementKind::PANEL_TOGGLE.default_classes())
            .attr("type", "button")
            .aria("label", self.toggle_label.get(ctx))
            .aria("controls", SIDEBAR_ID)
            .aria("expanded", expanded)
            .attr("x-ref", "toggle")
            .attr("x-bind:aria-expanded", "sidebar")
            .attr("x-on:click", "toggle()");
        let icon_class = ElementKind::PANEL_TOGGLE_ICON.default_classes();
        view! {
            <button ..&attrs>
                <span class={icon_class} aria-hidden="true">
                    {crate::sdui::icons::menu()}
                </span>
            </button>
        }
        .render_to(sink);
    }

    /// 标签标题依次取 `tab_title`、页头标题、面包屑末段与导航激活分支的末段，都没有时由浏览器用地址代替。
    pub(super) fn render_tabs(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Some(scope) = self.tabs_bar.as_ref() else {
            return;
        };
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
        bar.render(ctx, sink);
    }
}
