//! 骨架与导航体系：
//! 1. `Layout`（`crate::page`）：纯 HTML 文档壳；
//! 2. `PageLayout`：面向官网/落地页/公开页的通用页壳（header / main / footer / content width）；
//! 3. `AppLayout`：登录后无侧栏应用页壳（Brand + 轻量返回 + 时区/用户菜单/暗色切换 + 居中 SubNavigation，用于 `/account/*` 等）；
//! 4. `PanelLayout`：完整后台骨架（sidebar、topbar、content 三段式布局、应用切换器与多标签页，用于 `/admin/*`）。
//!
//! 权限裁剪是异步的而 render 是同步的，导航因此分成 `Navigation` 声明与 mount 里 await 出来的 `ResolvedNavigation` 可见树，render 只读后者。

mod app_layout;
mod brand;
mod breadcrumb;
mod layout;
mod locale_switch;
mod mode;
pub mod navigation;
mod page_header;
mod page_layout;
mod route_skeleton;
mod scroll_edges;
mod subnav;
mod tabs_bar;
#[cfg(test)]
mod tests;
mod theme_switch;
mod timezone_switch;
mod width;

pub use app_layout::AppLayout;
pub use brand::Brand;
pub use breadcrumb::{Breadcrumb, BreadcrumbItem};
pub use layout::PanelLayout;
pub use locale_switch::{LocaleChoice, LocaleSwitch};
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
pub use page_layout::PageLayout;
pub(crate) use route_skeleton::declare as declare_skeleton;
pub use route_skeleton::RouteSkeleton;
pub use subnav::{SubNavigation, SubNavigationPosition};
pub use theme_switch::ThemeSwitch;
pub use timezone_switch::{TimezoneChoice, TimezoneSwitch};
pub use width::ContentWidth;

crate::sdui::schema::impl_schema_render!(
    AppLayout,
    Brand,
    Breadcrumb,
    PageLayout,
    SubNavigation,
    ThemeSwitch
);
