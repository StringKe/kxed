mod access;
mod actions;
mod contract;
mod error;
mod pages;
mod records;
mod routes;
#[cfg(test)]
pub(crate) mod tests;

pub use access::{authorize_bounded, ResourceAccess, ResourceOperation, AUTHORIZE_CONCURRENCY};
pub use actions::{ActionScope, ActionTarget, ResourceAction};
pub use contract::{ResourceContract, ResourceFuture};
pub use error::{ResourceError, ResourceErrorKind};
pub use pages::{AfterCreate, CreatePage, EditPage, ListPage, RecordTarget, ViewPage};
pub use routes::ResourceRoutes;

use kxed_livecell_sdui::{page_message, ResourcePage};

pub const ACTION_SAVE: &str = "$resource.save";
pub const ACTION_DELETE: &str = "$resource.delete";
