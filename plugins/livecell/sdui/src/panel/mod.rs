//! Admin 面板骨架：sidebar、topbar、content 三段式布局，加上导航、面包屑与二级导航。
//! 权限裁剪是异步的而 render 是同步的，导航因此分成 `Navigation` 声明与
//! mount 里 await 出来的 `ResolvedNavigation` 可见树，render 只读后者。

mod brand;
mod breadcrumb;
mod layout;
pub mod navigation;
mod subnav;
#[cfg(test)]
mod tests;
mod theme_switch;
mod width;

pub use brand::Brand;
pub use breadcrumb::{Breadcrumb, BreadcrumbItem};
pub use layout::PanelLayout;
pub use navigation::{
    navigation_access, navigation_badge_html, navigation_badge_target, AllowAllNavigation,
    Navigation, NavigationAccess, NavigationAccessFn, NavigationAccessFuture, NavigationActive,
    NavigationBadge, NavigationBatchFuture, NavigationGroup, NavigationItem, NavigationVisibility,
    ResolvedGroup, ResolvedItem, ResolvedNavigation, DEFAULT_NAVIGATION_LABEL,
    NAVIGATION_CONCURRENCY,
};
pub use subnav::SubNavigation;
pub use theme_switch::ThemeSwitch;
pub use width::ContentWidth;

macro_rules! schema_panel {
    ($($component:ty),+ $(,)?) => {$(
        impl crate::schema::SchemaComponent for $component {
            fn render_schema(&self, context: &crate::ClosureCtx<'_>) -> crate::Html {
                self.render_with_context(context)
            }
        }
    )+};
}

schema_panel!(Brand, Breadcrumb, SubNavigation, ThemeSwitch);
