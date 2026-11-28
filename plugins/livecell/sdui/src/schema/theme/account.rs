//! 账户域槽位：全局搜索、用户菜单、租户切换器、简单页面壳与 TOTP 启用流程。

use super::kind::ElementKind;

/// 结果面板是输入框的兄弟节点而不是子节点：它绝对定位覆盖在页面之上，放进输入框的包裹层会被输入框的行高裁掉。
impl ElementKind {
    pub const GLOBAL_SEARCH: Self = Self::new("kxed-global-search");
    pub const GLOBAL_SEARCH_INPUT: Self = Self::new("kxed-global-search-input");
    pub const GLOBAL_SEARCH_ICON: Self = Self::new("kxed-global-search-icon");
    pub const GLOBAL_SEARCH_SHORTCUT: Self = Self::new("kxed-global-search-shortcut");
    pub const GLOBAL_SEARCH_PANEL: Self = Self::new("kxed-global-search-panel");
    pub const GLOBAL_SEARCH_GROUP: Self = Self::new("kxed-global-search-group");
    pub const GLOBAL_SEARCH_GROUP_LABEL: Self = Self::new("kxed-global-search-group-label");
    pub const GLOBAL_SEARCH_RESULT: Self = Self::new("kxed-global-search-result");
    pub const GLOBAL_SEARCH_RESULT_ICON: Self = Self::new("kxed-global-search-result-icon");
    pub const GLOBAL_SEARCH_RESULT_TITLE: Self = Self::new("kxed-global-search-result-title");
    pub const GLOBAL_SEARCH_RESULT_TEXT: Self = Self::new("kxed-global-search-result-text");
    pub const GLOBAL_SEARCH_RESULT_DESCRIPTION: Self =
        Self::new("kxed-global-search-result-description");
    pub const GLOBAL_SEARCH_STATUS: Self = Self::new("kxed-global-search-status");
    pub const GLOBAL_SEARCH_EMPTY: Self = Self::new("kxed-global-search-empty");
    pub const GLOBAL_SEARCH_ERROR: Self = Self::new("kxed-global-search-error");
}

/// 用户菜单与租户切换器共用「触发器加面板」的结构，语义不同：菜单里的项是动作，切换器里的项是导航链接或提交表单，因此各有一套槽位。
impl ElementKind {
    pub const USER_MENU: Self = Self::new("kxed-user-menu");
    pub const USER_MENU_TRIGGER: Self = Self::new("kxed-user-menu-trigger");
    pub const USER_MENU_PANEL: Self = Self::new("kxed-user-menu-panel");
    pub const USER_MENU_HEADER: Self = Self::new("kxed-user-menu-header");
    pub const USER_MENU_AVATAR: Self = Self::new("kxed-user-menu-avatar");
    pub const USER_MENU_NAME: Self = Self::new("kxed-user-menu-name");
    pub const USER_MENU_ROLES: Self = Self::new("kxed-user-menu-roles");
    pub const USER_MENU_ITEMS: Self = Self::new("kxed-user-menu-items");
    pub const USER_MENU_DIVIDER: Self = Self::new("kxed-user-menu-divider");
    pub const TENANT_SWITCHER: Self = Self::new("kxed-tenant-switcher");
    pub const TENANT_SWITCHER_TRIGGER: Self = Self::new("kxed-tenant-switcher-trigger");
    pub const TENANT_SWITCHER_PANEL: Self = Self::new("kxed-tenant-switcher-panel");
    pub const TENANT_SWITCHER_HEADING: Self = Self::new("kxed-tenant-switcher-heading");
    pub const TENANT_SWITCHER_GROUP: Self = Self::new("kxed-tenant-switcher-group");
    pub const TENANT_SWITCHER_FORM: Self = Self::new("kxed-tenant-switcher-form");
    pub const TENANT_SWITCHER_ITEM: Self = Self::new("kxed-tenant-switcher-item");
    pub const TENANT_SWITCHER_CURRENT: Self = Self::new("kxed-tenant-switcher-current");
    pub const TENANT_SWITCHER_EMPTY: Self = Self::new("kxed-tenant-switcher-empty");
}

/// 恢复码是一次性展示的明文列表，单独给槽位是为了让主题把它排成等宽多列，而不牵动正文排版。
impl ElementKind {
    pub const SIMPLE_PAGE: Self = Self::new("kxed-simple-page");
    pub const SIMPLE_PAGE_PANEL: Self = Self::new("kxed-simple-page-panel");
    pub const SIMPLE_PAGE_BRAND: Self = Self::new("kxed-simple-page-brand");
    pub const SIMPLE_PAGE_HEADING: Self = Self::new("kxed-simple-page-heading");
    pub const SIMPLE_PAGE_SUBHEADING: Self = Self::new("kxed-simple-page-subheading");
    pub const SIMPLE_PAGE_BODY: Self = Self::new("kxed-simple-page-body");
    pub const SIMPLE_PAGE_FOOTER: Self = Self::new("kxed-simple-page-footer");
    pub const TOTP_QR: Self = Self::new("kxed-totp-qr");
    pub const RECOVERY_CODES: Self = Self::new("kxed-recovery-codes");
    pub const RECOVERY_CODE: Self = Self::new("kxed-recovery-code");
}
