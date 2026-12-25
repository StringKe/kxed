//! Fly 后台资源级「历史版本 / 版本管理」一等集成：提供 `VersionHistorySource` 通用契约、`VersionHistoryPanel` 完整交互面板（支持嵌入详情页 Tab、独立版本页或侧边 Drawer）、`AuditVersionHistory`（`AuditHistoryVersionSource`）审计日志适配器与 `InMemoryVersionHistory` 内存实现。

mod audit_adapter;
mod audit_mapping;
mod contract;
mod memory;
mod memory_record;
mod panel;
mod panel_events;
mod panel_mutations;
mod panel_render;
mod panel_views;
mod source;
#[cfg(test)]
mod tests;

pub use audit_adapter::{AuditHistoryVersionSource, AuditPermissionResolver, AuditVersionHistory};
pub use contract::{
    PublishRequest, RollbackOutcome, RollbackRequest, VersionActor, VersionDiffPayload,
    VersionFieldValue, VersionId, VersionPage, VersionSnapshot, VersionSnapshotField,
    VersionSummary,
};
pub use memory::InMemoryVersionHistory;
pub use memory_record::InMemoryVersionRecord;
pub use panel::{
    ACTION_VERSION_CANCEL_ROLLBACK, ACTION_VERSION_COMPARE_CURRENT,
    ACTION_VERSION_CONFIRM_ROLLBACK, ACTION_VERSION_LOAD_MORE, ACTION_VERSION_OPEN_ROLLBACK,
    ACTION_VERSION_PREVIEW, ACTION_VERSION_PUBLISH, ACTION_VERSION_REFRESH,
    ACTION_VERSION_RETURN_CURRENT, ACTION_VERSION_SELECT_COMPARE, ACTION_VERSION_SET_DIFF_MODE,
    ACTION_VERSION_SWAP_COMPARE, ACTION_VERSION_TOGGLE_ONLY_CHANGES, RollbackConfirmState,
    VersionHistoryPanel, VersionPanelMode, VersionPanelView,
};
pub use source::{VersionActionPermission, VersionHistorySource};

pub use crate::sdui::versioning::{
    DiffSummary, DiffViewMode, FieldDiff, FieldDiffKind, FieldDiffRow, LineDiffOptions,
    VersionStatus,
};
