//! 应用层依赖 SDUI 组件；数据操作留在异步 handler 中，render 只使用已取得的状态。

pub mod account;
mod audit;
pub mod dashboard;
pub mod frontend;
pub mod i18n;
pub(crate) mod icons;
pub mod ops;
pub mod pages;
pub mod panel;
pub mod parts;
pub mod refresh;
pub mod relation;
pub mod resource;
#[cfg(feature = "fly-seaorm")]
pub mod seaorm;
pub mod versioning;

pub use crate::sdui;
#[cfg(test)]
pub(crate) use crate::sdui::strip_kx_anchors;
pub use account::{
    AbilityOption, AccountIdentifier, AccountLifecycleEvent, AccountLifecycleSink, ApiTokenError,
    ApiTokenService, ApiTokenSummary, ApiTokensPage, IssueApiTokenRequest, IssuedApiToken,
    LoginFieldConfig, PasswordHasher, PasswordParams, RecoveryCodeEntry, SecurityStamp,
    SharedApiTokenService, Tenancy, TotpEngine, TotpSealer,
};
pub use audit::{
    AuditActorId, AuditStamp, REDACTED_PLACEHOLDER, RecordAudit, redact_sensitive_payload,
    redact_sensitive_payload_with,
};
pub use dashboard::{
    ACTION_REFRESH, ACTION_RETRY, DashboardContract, DashboardLoadCtx, DashboardPage,
    DashboardWidget, DashboardWidgets, WIDGET_LOAD_CONCURRENCY, WIDGET_LOAD_TIMEOUT,
    WIDGET_ROUND_TIMEOUT, WidgetData,
};
pub const ADMIN_STYLE: crate::Style = crate::style!(file: "assets/admin.css");
/// 应用启动页的样式，与 [`ADMIN_STYLE`] 一起挂到启动页文档上。
pub const APP_LAUNCHER_STYLE: crate::Style = crate::style!(file: "assets/app-launcher.css");
pub use frontend::{
    FrontendAssets, FrontendCsp, FrontendCtx, FrontendFile, FrontendPage, FrontendRequest,
    FrontendRoute,
};
pub use pages::{
    FlyPage, FormSubmitFuture, PageBody, PageContract, PageGrid, PageScope, PageState, PageTrigger,
    PageWorkbench, RefreshPlan, RefreshTarget,
};
pub use panel::{
    AccountLinks, AppLink, AppSwitcherMode, DocumentLayout, FrameVisit, IntoLabel, Label, Layout,
    NAVIGATION_DECISION_TIMEOUT, Panel, PanelAccess, PanelBadge, PanelFrame, PanelFrameView,
    PanelFramer, PanelNotification, PanelNotificationPage, PanelNotificationSource,
    PanelShellHandle, PanelShellLayout, PanelTheme, Radius, TimezoneConfig, TimezoneError,
    TimezoneSwitcher, TopbarCtx, UtcRange, ViewerTimezone, collect_shells,
};
pub use parts::{
    ACTION_FORM_RELOAD, ACTION_FORM_SAVE, ACTION_SAVE_CANCEL_CONFIRM, ACTION_SAVE_CONFIRM,
    ACTION_SELECT_PAGE_TAB, DraftVersion, FlyForm, FlyFormOutcome, FlyFormRender,
    FlyFormSubmitRejection, FlyTable, FormConfirm, PageActionOutcome, PageActionPhase, PageActions,
    PageTabItem, PageTabs, PendingPageAction, PendingSaveConfirm, ValidatedPageAction,
    merge_schema_states, parse_tab_query, with_tab_query,
};
pub use refresh::{
    DEFAULT_REFRESH_COALESCE, MIN_REFRESH_COALESCE, MIN_REFRESH_INTERVAL, RefreshPolicy,
};
pub use relation::RelationPages;
pub use resource::{
    ACTION_DELETE, ACTION_DISMISS_FEEDBACK, ACTION_DISMISS_SECRET, ACTION_SAVE,
    ACTION_SELECT_VIEW_TAB, AUTHORIZE_CONCURRENCY, ActionDiagnostic, ActionScope, ActionTarget,
    AfterCreate, AfterUpdate, BulkItemFailure, BulkReport, CreatePage, DEFAULT_FEEDBACK_TTL,
    DEFAULT_SECRET_TTL, DetailFieldDiagnostic, DetailFieldStatus, DetailProjectionReport,
    DiagnosticHealth, EditPage, ExportAction, FormData, FormScope, ImportAction, ListPage,
    MAX_PENDING_FEEDBACKS, OneTimeSecret, OperationAction, OperationAuditEvent, OperationCtx,
    OperationOutcome, OperationPreview, OperationRequest, OperationTargetCtx, PageSlotCtx,
    PageSlots, RecordHeading, RecordTarget, RecordTrail, ResourceAccess, ResourceAction,
    ResourceActionMap, ResourceContract, ResourceError, ResourceErrorKind, ResourceFeedbackStore,
    ResourceOperation, ResourcePageKind, ResourceProcedures, ResourceReply, ResourceRoutes,
    SecretReveal, SecretRevealStore, SidebarPlacement, SlotOverride, VIEW_TAB_QUERY_KEY, ViewBlock,
    ViewContent, ViewContentValidation, ViewPage, ViewTab, authorize_bounded,
    diagnose_detail_projection, diagnose_detail_value, field_errors_to_resource_error,
    plan_list_filter,
};
pub use versioning::{
    ACTION_VERSION_CANCEL_ROLLBACK, ACTION_VERSION_COMPARE_CURRENT,
    ACTION_VERSION_CONFIRM_ROLLBACK, ACTION_VERSION_LOAD_MORE, ACTION_VERSION_OPEN_ROLLBACK,
    ACTION_VERSION_PREVIEW, ACTION_VERSION_PUBLISH, ACTION_VERSION_REFRESH,
    ACTION_VERSION_RETURN_CURRENT, ACTION_VERSION_SELECT_COMPARE, ACTION_VERSION_SET_DIFF_MODE,
    ACTION_VERSION_SWAP_COMPARE, ACTION_VERSION_TOGGLE_ONLY_CHANGES, AuditHistoryVersionSource,
    AuditPermissionResolver, AuditVersionHistory, InMemoryVersionHistory, InMemoryVersionRecord,
    PublishRequest, RollbackConfirmState, RollbackOutcome, RollbackRequest,
    VersionActionPermission, VersionActor, VersionDiffPayload, VersionFieldValue,
    VersionHistoryPanel, VersionHistorySource, VersionId, VersionPage, VersionPanelMode,
    VersionPanelView, VersionSnapshot, VersionSnapshotField, VersionStatus, VersionSummary,
};
