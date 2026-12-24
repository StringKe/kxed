//! 导航数据模型与解析。授权判定是异步的而 render 是同步的，两者之间必须隔一次 mount 或 event：
//! 组件在 mount 里 `navigation.resolve(&access, ctx.viewer(), ctx.path()).await` 存下可见树，render 只把那份结果交给 `PanelLayout::navigation`，在 render 里无法 await。

mod access;
mod active;
mod badge;
mod group;
mod initials;
mod item;
mod nest;
mod pending;
mod render;
mod resolved;
mod split;
mod top;
mod tree;

pub use access::{
    navigation_access, AllowAllNavigation, NavigationAccess, NavigationAccessFn,
    NAVIGATION_CONCURRENCY,
};
pub use active::{normalize_path, NavigationActive};
pub use badge::{
    navigation_badge_html, navigation_badge_name_html, navigation_badge_name_target,
    navigation_badge_target, NavigationBadge,
};
pub use group::NavigationGroup;
pub use item::NavigationItem;
pub use render::DEFAULT_NAVIGATION_LABEL;
pub use resolved::{ResolvedGroup, ResolvedItem, ResolvedNavigation};
pub use tree::Navigation;

pub(crate) use render::{collapsed_tooltip, render_navigation};
pub(crate) use split::sections;
pub(crate) use top::render_top_navigation;
