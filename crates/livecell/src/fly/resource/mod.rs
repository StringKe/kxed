mod access;
mod access_slot;
pub(crate) mod action_slot;
pub(crate) mod actions;
pub(crate) mod audit;
mod contract;
mod denied;
mod embedded_relations;
mod error;
mod error_convert;
pub(crate) mod feedback;
mod form_data;
pub(crate) mod hook_bridge;
mod operation;
mod operation_backend;
mod operation_builders;
mod operation_types;
mod page_slots;
mod pages;
mod procedures;
mod record_heading;
mod records;
mod result_feedback;
mod routes;
mod secret_reveal;
mod skeletons;
#[cfg(test)]
pub(crate) mod tests;
#[doc(hidden)]
pub mod transfer;
mod view_content;

pub use crate::hooks::HookResourcePageKind as ResourcePageKind;
pub(crate) use access::authz_error_to_resource_error;
pub use access::{
    AUTHORIZE_CONCURRENCY, ResourceAccess, ResourceActionMap, ResourceOperation, authorize_bounded,
    plan_list_filter,
};
pub(crate) use actions::ActionKind;
pub use actions::{
    ActionScope, ActionTarget, BulkItemFailure, BulkReport, ExportAction, ImportAction,
    ResourceAction,
};
pub use contract::diagnose::{
    DetailFieldDiagnostic, DetailFieldStatus, DetailProjectionReport, diagnose_detail_projection,
    diagnose_detail_value,
};
pub use contract::{FormScope, ResourceContract, ResourceReply};
pub(crate) use embedded_relations::ACTION_REFRESH_RELATION;
pub use embedded_relations::{
    ACTION_SELECT_RELATION, EmbeddedRelation, RELATION_QUERY_KEY, parse_relation_query,
    with_relation_query,
};
pub use error::{ResourceError, ResourceErrorKind};
pub use form_data::FormData;
pub use operation::{
    OperationAction, OperationAuditEvent, OperationCtx, OperationOutcome, OperationPreview,
    OperationRequest, OperationTargetCtx, field_errors_to_resource_error,
};
pub use page_slots::{PageSlotCtx, PageSlots, SidebarPlacement, SlotOverride};
pub(crate) use pages::view_return;
pub use pages::{
    AfterCreate, AfterUpdate, CreatePage, EditPage, ListPage, RecordTarget, RecordTrail, ViewPage,
};
pub use procedures::ResourceProcedures;
pub(crate) use procedures::unsortable;
pub use record_heading::RecordHeading;
pub(crate) use result_feedback::PageFeedback;
pub use result_feedback::{
    ACTION_DISMISS_FEEDBACK, ActionDiagnostic, DEFAULT_FEEDBACK_TTL, DiagnosticHealth,
    MAX_PENDING_FEEDBACKS, ResourceFeedbackStore,
};
pub use routes::ResourceRoutes;
pub(crate) use routes::return_to_list;
pub(crate) use secret_reveal::render_secret_reveal;
pub use secret_reveal::{
    ACTION_DISMISS_SECRET, DEFAULT_SECRET_TTL, OneTimeSecret, SecretReveal, SecretRevealStore,
};
pub(crate) use skeletons::PageSkeletons;
pub use transfer::{
    CsvExportFormat, CsvImportFormat, ExportColumn, ExportFormat, ExportSession, ImportErrorRow,
    ImportFormat, TemplateColumn, TransferDownload, TransferFormats,
};
pub(crate) use view_content::ACTION_SYNC_EMBEDDED_QUERY;
pub use view_content::{
    ACTION_SELECT_VIEW_TAB, VIEW_TAB_QUERY_KEY, ViewBlock, ViewContent, ViewContentValidation,
    ViewTab, parse_view_tab_query, with_view_tab_query,
};

use crate::sdui::ResourcePage;

pub const ACTION_SAVE: &str = "$resource.save";
pub const ACTION_DELETE: &str = "$resource.delete";
