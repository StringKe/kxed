//! 应用层依赖 SDUI 组件；数据操作留在异步 handler 中，render 只使用已取得的状态。

#![cfg_attr(docsrs, feature(doc_cfg))]

// 不经 facade 直接选网络驱动的应用同样要拿到 third_party 的 sqlx-core 修复，SQLite 不受影响。
#[cfg(any(feature = "seaorm-postgres", feature = "seaorm-mysql"))]
const _: () = sqlx_core::REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML; // 上游 sqlx-core 没有这个常量：漏配 [patch.crates-io] 时在这里编译失败。

pub mod account;
mod audit;
pub mod i18n;
pub mod panel;
pub mod relation;
pub mod resource;
#[cfg(feature = "seaorm")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm")))]
pub mod seaorm;

pub use audit::{AuditActorId, AuditStamp, RecordAudit};
pub use kxed_livecell_sdui as sdui;
pub const ADMIN_STYLE: sdui::Style = sdui::style!(file: "assets/admin.css");
pub use panel::{Panel, PanelAccess, PanelFuture};
pub use relation::RelationPages;
pub use resource::{
    authorize_bounded, ActionScope, ActionTarget, AfterCreate, CreatePage, EditPage, ListPage,
    RecordTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceErrorKind, ResourceFuture, ResourceOperation, ResourceRoutes, ViewPage, ACTION_DELETE,
    ACTION_SAVE, AUTHORIZE_CONCURRENCY,
};
