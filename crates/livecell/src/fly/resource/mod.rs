mod access;
mod access_slot;
pub(crate) mod action_slot;
mod actions;
mod contract;
mod error;
mod feedback;
mod pages;
mod procedures;
mod records;
mod routes;
#[cfg(test)]
pub(crate) mod tests;
#[doc(hidden)]
pub mod transfer;

pub use access::{authorize_bounded, ResourceAccess, ResourceOperation, AUTHORIZE_CONCURRENCY};
pub(crate) use actions::ActionKind;
pub use actions::{
    ActionScope, ActionTarget, BulkItemFailure, BulkReport, ExportAction, ImportAction,
    ResourceAction,
};
pub use contract::ResourceContract;
pub use error::{ResourceError, ResourceErrorKind};
pub(crate) use pages::view_return;
pub use pages::{AfterCreate, CreatePage, EditPage, ListPage, RecordTarget, ViewPage};
pub(crate) use procedures::unsortable;
pub use procedures::ResourceProcedures;
pub(crate) use routes::return_to_list;
pub use routes::ResourceRoutes;
pub use transfer::{
    CsvExportFormat, CsvImportFormat, ExportColumn, ExportFormat, ExportSession, ImportErrorRow,
    ImportFormat, TemplateColumn, TransferDownload, TransferFormats,
};

use crate::sdui::ResourcePage;

pub const ACTION_SAVE: &str = "$resource.save";
pub const ACTION_DELETE: &str = "$resource.delete";
