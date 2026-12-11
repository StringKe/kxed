mod access;
mod access_slot;
pub(crate) mod action_slot;
mod actions;
mod contract;
mod embedded_relations;
mod error;
mod feedback;
mod form_data;
mod hooks;
mod operation;
mod operation_types;
mod pages;
mod procedures;
mod records;
mod routes;
mod secret_reveal;
#[cfg(test)]
pub(crate) mod tests;
#[doc(hidden)]
pub mod transfer;

pub(crate) use access::authz_error_to_resource_error;
pub use access::{
    authorize_bounded, plan_list_filter, ResourceAccess, ResourceActionMap, ResourceOperation,
    AUTHORIZE_CONCURRENCY,
};
pub(crate) use actions::ActionKind;
pub use actions::{
    ActionScope, ActionTarget, BulkItemFailure, BulkReport, ExportAction, ImportAction,
    ResourceAction,
};
pub use contract::ResourceContract;
pub use embedded_relations::{
    parse_relation_query, with_relation_query, EmbeddedRelation, ACTION_SELECT_RELATION,
    RELATION_QUERY_KEY,
};
pub use error::{ResourceError, ResourceErrorKind};
pub use form_data::FormData;
pub(crate) use hooks::{wrap_create_hooks, wrap_resource_hooks, wrap_view_hooks};
pub use hooks::{ResourcePageKind, ResourceRenderHook};
pub use operation::{
    field_errors_to_resource_error, OperationAction, OperationAuditEvent, OperationCtx,
    OperationOutcome, OperationPreview, OperationRequest,
};
pub(crate) use pages::view_return;
pub use pages::{AfterCreate, CreatePage, EditPage, ListPage, RecordTarget, ViewPage};
pub(crate) use procedures::unsortable;
pub use procedures::ResourceProcedures;
pub(crate) use routes::return_to_list;
pub use routes::ResourceRoutes;
pub(crate) use secret_reveal::prepend_secret_reveal;
pub use secret_reveal::{
    OneTimeSecret, SecretReveal, SecretRevealStore, ACTION_DISMISS_SECRET, DEFAULT_SECRET_TTL,
};
pub use transfer::{
    CsvExportFormat, CsvImportFormat, ExportColumn, ExportFormat, ExportSession, ImportErrorRow,
    ImportFormat, TemplateColumn, TransferDownload, TransferFormats,
};

use crate::sdui::ResourcePage;

pub const ACTION_SAVE: &str = "$resource.save";
pub const ACTION_DELETE: &str = "$resource.delete";
