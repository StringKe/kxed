//! 面板域槽位：admin 三段式骨架、侧栏导航、面包屑、二级导航与配色切换器。
//! 折叠与配色是 data 属性上的状态而不是第二套 class，morph 因此不会换掉整棵子树。

use super::kind::ElementKind;

/// 骨架：sidebar 与 main 并排，main 内再分 topbar 与 content。
/// 内容区宽度由 `--kxed-content-max` 收口，档位写在 `data-kxed-content` 上供主题覆盖。
impl ElementKind {
    pub const PANEL: Self = Self::new("kxed-panel");
    pub const PANEL_SIDEBAR: Self = Self::new("kxed-panel-sidebar");
    pub const PANEL_SIDEBAR_HEADER: Self = Self::new("kxed-panel-sidebar-header");
    pub const PANEL_SIDEBAR_BODY: Self = Self::new("kxed-panel-sidebar-body");
    pub const PANEL_SIDEBAR_FOOTER: Self = Self::new("kxed-panel-sidebar-footer");
    pub const PANEL_MAIN: Self = Self::new("kxed-panel-main");
    pub const PANEL_TOPBAR: Self = Self::new("kxed-panel-topbar");
    pub const PANEL_TOPBAR_START: Self = Self::new("kxed-panel-topbar-start");
    pub const PANEL_TOPBAR_END: Self = Self::new("kxed-panel-topbar-end");
    pub const PANEL_TOGGLE: Self = Self::new("kxed-panel-toggle");
    pub const PANEL_TOGGLE_ICON: Self = Self::new("kxed-panel-toggle-icon");
    pub const PANEL_CONTENT: Self = Self::new("kxed-panel-content");
    pub const PANEL_CONTENT_INNER: Self = Self::new("kxed-panel-content-inner");
    pub const PANEL_HEADER: Self = Self::new("kxed-panel-header");
    pub const PANEL_HEADER_ACTIONS: Self = Self::new("kxed-panel-header-actions");
    pub const PANEL_HEADING: Self = Self::new("kxed-panel-heading");
    pub const PANEL_SUBHEADING: Self = Self::new("kxed-panel-subheading");
}

/// 品牌位：logo 与名称各占一个槽，侧栏折叠时只保留 logo。
impl ElementKind {
    pub const BRAND: Self = Self::new("kxed-brand");
    pub const BRAND_LOGO: Self = Self::new("kxed-brand-logo");
    pub const BRAND_NAME: Self = Self::new("kxed-brand-name");
}

/// 侧栏导航：分组、条目与下挂子条目。激活态写在 `aria-current` 与 `data-kxed-active` 上，
/// 前者给辅助技术，后者给样式，两者不重复表达同一件事。
impl ElementKind {
    pub const NAVIGATION: Self = Self::new("kxed-navigation");
    pub const NAV_GROUP: Self = Self::new("kxed-nav-group");
    pub const NAV_GROUP_HEADER: Self = Self::new("kxed-nav-group-header");
    pub const NAV_GROUP_LABEL: Self = Self::new("kxed-nav-group-label");
    pub const NAV_GROUP_ICON: Self = Self::new("kxed-nav-group-icon");
    pub const NAV_GROUP_ITEMS: Self = Self::new("kxed-nav-group-items");
    pub const NAV_ITEM: Self = Self::new("kxed-nav-item");
    pub const NAV_ITEM_ICON: Self = Self::new("kxed-nav-item-icon");
    pub const NAV_ITEM_LABEL: Self = Self::new("kxed-nav-item-label");
    pub const NAV_CHILDREN: Self = Self::new("kxed-nav-children");
    pub const NAV_BADGE: Self = Self::new("kxed-nav-badge");
    /// 没有图标的条目与分组头在桌面折叠态显示的首字徽记。
    pub const NAV_INITIAL: Self = Self::new("kxed-nav-initial");
    /// 条目与分组头外层的 Tooltip，只在桌面折叠态显示名称。
    pub const NAV_TOOLTIP: Self = Self::new("kxed-nav-tooltip");
}

/// 面包屑与二级导航：面包屑最后一段是 `aria-current="page"` 的纯文本，不是链接。
impl ElementKind {
    pub const BREADCRUMBS: Self = Self::new("kxed-breadcrumbs");
    pub const BREADCRUMB_ITEM: Self = Self::new("kxed-breadcrumb-item");
    pub const BREADCRUMB_LINK: Self = Self::new("kxed-breadcrumb-link");
    pub const BREADCRUMB_CURRENT: Self = Self::new("kxed-breadcrumb-current");
    pub const BREADCRUMB_SEPARATOR: Self = Self::new("kxed-breadcrumb-separator");
    pub const SUB_NAVIGATION: Self = Self::new("kxed-sub-navigation");
    pub const SUB_NAV_ITEM: Self = Self::new("kxed-sub-nav-item");
}

/// 配色切换器：SegmentedControl sm 档的一组 radio，选项是包住 radio 的 label。
impl ElementKind {
    pub const THEME_SWITCH: Self = Self::new("kxed-theme-switch");
    pub const THEME_SWITCH_OPTION: Self = Self::new("kxed-theme-switch-option");
}
