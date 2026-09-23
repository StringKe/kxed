mod create;
mod edit;
mod list;
mod view;

pub use create::{AfterCreate, CreatePage};
pub use edit::EditPage;
pub use list::{ListPage, RecordTarget};
pub use view::ViewPage;
