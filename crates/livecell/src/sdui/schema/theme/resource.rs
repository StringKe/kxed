//! Resource 页面骨架的槽位：页头、页体、表单动作条与仪表盘三段。前缀带 RESOURCE_，与字段、表格、widget 槽位分开，主题可以只替换页面外壳。

use super::kind::ElementKind;

impl ElementKind {
    pub const RESOURCE_PAGE: Self = Self::new("kxed-resource-page");
    pub const RESOURCE_PAGE_HEADER: Self = Self::new("kxed-resource-page-header");
    pub const RESOURCE_PAGE_HEADINGS: Self = Self::new("kxed-resource-page-headings");
    pub const RESOURCE_PAGE_HEADING: Self = Self::new("kxed-resource-page-heading");
    pub const RESOURCE_PAGE_SUBHEADING: Self = Self::new("kxed-resource-page-subheading");
    pub const RESOURCE_PAGE_STATUS: Self = Self::new("kxed-resource-page-status");
    pub const RESOURCE_PAGE_META: Self = Self::new("kxed-resource-page-meta");
    pub const RESOURCE_PAGE_ACTIONS: Self = Self::new("kxed-resource-page-actions");
    pub const RESOURCE_PAGE_SUMMARY: Self = Self::new("kxed-resource-page-summary");
    pub const RESOURCE_PAGE_LAYOUT: Self = Self::new("kxed-resource-page-layout");
    pub const RESOURCE_PAGE_MAIN: Self = Self::new("kxed-resource-page-main");
    pub const RESOURCE_PAGE_SIDEBAR: Self = Self::new("kxed-resource-page-sidebar");
    pub const RESOURCE_PAGE_FOOTER: Self = Self::new("kxed-resource-page-footer");
    pub const RESOURCE_PAGE_BODY: Self = Self::new("kxed-resource-page-body");
    pub const RESOURCE_PAGE_MESSAGE: Self = Self::new("kxed-resource-page-message");
    pub const RESOURCE_FORM: Self = Self::new("kxed-resource-form");
    pub const RESOURCE_FORM_FOOTER: Self = Self::new("kxed-resource-form-footer");
    pub const RESOURCE_FORM_ACTIONS: Self = Self::new("kxed-resource-form-actions");
    pub const RESOURCE_DASHBOARD: Self = Self::new("kxed-resource-dashboard");
    pub const RESOURCE_DASHBOARD_HEADER: Self = Self::new("kxed-resource-dashboard-header");
    pub const RESOURCE_DASHBOARD_BODY: Self = Self::new("kxed-resource-dashboard-body");
    pub const RESOURCE_DASHBOARD_FOOTER: Self = Self::new("kxed-resource-dashboard-footer");
}
