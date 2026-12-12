//! 骨架与导航体系：依次分层为 `Layout`、`PageLayout`、`AppLayout`（无侧栏应用壳）与 `PanelLayout`（完整后台骨架）。
//! 导航拆分为声明式 `Navigation` 与异步权限裁剪后的 `ResolvedNavigation`，同步 render 只读后者。

mod app_layout;
mod brand;
mod breadcrumb;
pub(crate) mod hook_slots;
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
    HelpAction,
    LocaleSwitch,
    PageHeader,
    PageLayout,
    PanelLayout,
    SubNavigation,
    ThemeSwitch,
    TimezoneSwitch
);
