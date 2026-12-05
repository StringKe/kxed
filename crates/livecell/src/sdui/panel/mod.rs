//! Admin 面板骨架：sidebar、topbar、content 三段式布局，加上侧栏与顶栏导航、多标签页栏、面包屑与二级导航。
//! 权限裁剪是异步的而 render 是同步的，导航因此分成 `Navigation` 声明与 mount 里 await 出来的 `ResolvedNavigation` 可见树，render 只读后者。

mod brand;
mod breadcrumb;
mod layout;
mod mode;
pub mod navigation;
mod page_header;
mod route_skeleton;
mod scroll_edges;
mod subnav;
mod tabs_bar;
#[cfg(test)]
mod tests;
mod theme_switch;
mod timezone_switch;
mod width;

pub use brand::Brand;
pub use breadcrumb::{Breadcrumb, BreadcrumbItem};
pub use layout::PanelLayout;
pub use mode::NavigationMode;
pub use navigation::{
    navigation_access, navigation_badge_html, navigation_badge_name_html,
    navigation_badge_name_target, navigation_badge_target, AllowAllNavigation, Navigation,
    NavigationAccess, NavigationAccessFn, NavigationActive, NavigationBadge, NavigationGroup,
    NavigationItem, ResolvedGroup, ResolvedItem, ResolvedNavigation, DEFAULT_NAVIGATION_LABEL,
    NAVIGATION_CONCURRENCY,
};
pub use page_header::{
    HelpAction, HelpCallout, HelpCalloutTone, HelpContent, HelpVideo, PageHeader,
};
pub(crate) use route_skeleton::declare as declare_skeleton;
pub use route_skeleton::RouteSkeleton;
pub use subnav::{SubNavigation, SubNavigationPosition};
pub use theme_switch::ThemeSwitch;
pub use timezone_switch::{TimezoneChoice, TimezoneSwitch};
pub use width::ContentWidth;

macro_rules! schema_panel {
    ($($component:ty),+ $(,)?) => {$(
        impl crate::sdui::schema::SchemaComponent for $component {
            fn render_schema(&self, ctx: &crate::sdui::ClosureCtx<'_>) -> crate::sdui::Html {
                self.render_with_context(ctx)
            }
        }
    )+};
}

schema_panel!(Brand, Breadcrumb, SubNavigation, ThemeSwitch);
