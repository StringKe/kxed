//! 应用层依赖 SDUI 组件；数据操作留在异步 handler 中，render 只使用已取得的状态。

pub mod account;
mod audit;
pub mod dashboard;
pub mod i18n;
pub(crate) mod icons;
pub mod ops;
pub mod pages;
pub mod panel;
pub mod parts;
pub mod relation;
pub mod resource;
#[cfg(feature = "fly-seaorm")]
#[cfg_attr(docsrs, doc(cfg(feature = "fly-seaorm")))]
pub mod seaorm;

pub use crate::sdui;
#[cfg(test)]
pub(crate) fn strip_kx_anchors(html: &str) -> String {
    let mut no_comments = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(pos) = rest.find("<!--") {
        no_comments.push_str(&rest[..pos]);
        let after = &rest[pos + 4..];
        if after.starts_with("kx:") || after.starts_with("/kx:") {
            if let Some(end) = after.find("-->") {
                rest = &after[end + 3..];
                continue;
            }
        }
        no_comments.push_str("<!--");
        rest = after;
    }
    no_comments.push_str(rest);
    let mut out = String::with_capacity(no_comments.len());
    let mut rest = no_comments.as_str();
    while let Some(pos) = rest.find(" data-kx-s=\"") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + " data-kx-s=\"".len()..];
        if let Some(end) = after.find('"') {
            let val = &after[..end];
            if !val.is_empty() && val.bytes().all(|b| b.is_ascii_digit() || b == b',') {
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push_str(" data-kx-s=\"");
        rest = after;
    }
    out.push_str(rest);
    out
}
pub use account::{
    AbilityOption, AccountIdentifier, AccountLifecycleEvent, AccountLifecycleSink, ApiTokenError,
    ApiTokenService, ApiTokenSummary, ApiTokensPage, IssueApiTokenRequest, IssuedApiToken,
    LoginFieldConfig, PasswordHasher, PasswordParams, RecoveryCodeEntry, SecurityStamp,
    SharedApiTokenService, Tenancy, TotpEngine, TotpSealer,
};
pub use audit::{AuditActorId, AuditStamp, RecordAudit};
pub use dashboard::{
    DashboardContract, DashboardLoadCtx, DashboardPage, DashboardWidget, DashboardWidgets,
    WidgetData, ACTION_REFRESH, ACTION_RETRY, WIDGET_LOAD_CONCURRENCY, WIDGET_LOAD_TIMEOUT,
    WIDGET_ROUND_TIMEOUT,
};
pub const ADMIN_STYLE: crate::Style = crate::style!(file: "assets/admin.css");
pub use pages::{FlyPage, PageBody, PageContract, PageGrid, PageState};
pub use panel::{
    collect_shells, AccountLinks, AppLink, AppSwitcherMode, DocumentLayout, FrameVisit, IntoLabel,
    Label, Layout, Panel, PanelAccess, PanelFrame, PanelFrameView, PanelFramer, PanelNotification,
    PanelNotificationPage, PanelNotificationSource, PanelShellHandle, PanelShellLayout, PanelTheme,
    Radius, TimezoneConfig, TimezoneError, TimezoneSwitcher, TopbarCtx, UtcRange, ViewerTimezone,
    NAVIGATION_DECISION_TIMEOUT,
};
pub use parts::{
    merge_schema_states, parse_tab_query, with_tab_query, DraftVersion, FlyForm, FlyFormOutcome,
    FlyFormRender, FlyFormSubmitRejection, FlyTable, PageActionOutcome, PageActions, PageTabItem,
    PageTabs, PendingPageAction, ValidatedPageAction, ACTION_FORM_RELOAD, ACTION_FORM_SAVE,
    ACTION_SELECT_PAGE_TAB,
};
pub use relation::RelationPages;
pub use resource::{
    authorize_bounded, plan_list_filter, ActionScope, ActionTarget, AfterCreate, BulkItemFailure,
    BulkReport, CreatePage, EditPage, ExportAction, FormData, ImportAction, ListPage,
    OneTimeSecret, RecordHeading, RecordTarget, ResourceAccess, ResourceAction, ResourceActionMap,
    ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation, ResourcePageKind,
    ResourceProcedures, ResourceRoutes, SecretReveal, SecretRevealStore, ViewPage, ACTION_DELETE,
    ACTION_DISMISS_SECRET, ACTION_SAVE, AUTHORIZE_CONCURRENCY, DEFAULT_SECRET_TTL,
};
