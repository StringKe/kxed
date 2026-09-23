mod access;
mod actions;
mod contract;
mod create;
mod edit;
mod error;
mod list;
mod records;
mod routes;
#[cfg(test)]
mod tests;
mod view;

pub use access::{ResourceAccess, ResourceOperation};
pub use actions::{ActionScope, ActionTarget, ResourceAction};
pub use contract::{ResourceContract, ResourceFuture};
pub use create::{AfterCreate, CreatePage};
pub use edit::EditPage;
pub use error::{ResourceError, ResourceErrorKind};
pub use list::{ListPage, RecordTarget};
pub use routes::ResourceRoutes;
pub use view::ViewPage;

use kxed_livecell_sdui::{page_message, ResourcePage};

pub const ACTION_SAVE: &str = "$resource.save";
pub const ACTION_DELETE: &str = "$resource.delete";
