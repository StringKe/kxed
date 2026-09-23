//! 应用层依赖 SDUI 组件；数据操作留在异步 handler 中，render 只使用已取得的状态。

pub mod relation;
pub mod resource;
#[cfg(feature = "seaorm")]
pub mod seaorm;

pub use kxed_livecell_sdui as sdui;
pub use relation::RelationPages;
pub use resource::{
    ActionScope, ActionTarget, AfterCreate, CreatePage, EditPage, ListPage, RecordTarget,
    ResourceAccess, ResourceAction, ResourceContract, ResourceError, ResourceErrorKind,
    ResourceFuture, ResourceOperation, ResourceRoutes, ViewPage, ACTION_DELETE, ACTION_SAVE,
};
