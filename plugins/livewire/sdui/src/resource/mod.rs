//! Resource：一份显式契约加四个页面骨架与一个仪表盘骨架。`ResourceContract` 声明表格、
//! 表单、详情与五个数据操作，`ListPage`、`CreatePage`、`EditPage`、`ViewPage` 据此组装成
//! 四个 `LiveComponent`；页面之间只用 URL 跳转，列表到编辑带的是 id。

//! kxed 有 ORM 但没有 migration、没有运行时 schema 反射，组件树也不执行 SQL，表单与表格
//! 因此不从模型元数据长出来，写操作全部经 handler 调用 service；relation manager 的
//! attach/detach/pivot、软删除 trait 与自动租户 global scope 同理不做。

//! 多进程语义写在 `ResourceContract::mount_form` 上：N>1 下页面会在另一个进程重挂，
//! 一次性副作用必须按 `MountReason` 抑制。

mod chrome;
mod contract;
mod create;
mod dashboard;
mod edit;
mod error;
mod form;
mod list;
mod routes;
#[cfg(test)]
mod tests;
mod view;

pub use chrome::{page_message, ResourcePage};
pub use contract::{ResourceContract, ResourceFuture};
pub use create::{AfterCreate, CreatePage};
pub use dashboard::Dashboard;
pub use edit::EditPage;
pub use error::{ResourceError, ResourceErrorKind};
pub use form::FormState;
pub use list::{ListPage, RecordTarget};
pub use routes::ResourceRoutes;
pub use view::ViewPage;

use crate::schema::ClosureCtx;
use crate::{RenderContext, Style};

/// 表单页提交的 wire 目标。`$` 前缀是框架命名空间，与产品自己的动作名不会撞。
pub const ACTION_SAVE: &str = "$resource.save";

/// 删除的 wire 目标。列表页按行传主键，编辑页与详情页用当前记录的 id。
pub const ACTION_DELETE: &str = "$resource.delete";

/// Resource 页面共用的样式。四个页面骨架都在 `LiveComponent::styles` 里交出它。
pub(crate) fn styles() -> Vec<Style> {
    vec![crate::style!(file: "assets/resource.css")]
}

/// runtime 的 `RenderContext` 转成 schema 求值上下文。`SchemaRender::render` 按值收组件，
/// 仪表盘的 widget 存在 `self` 里搬不走，因此这里直接取一次上下文再逐块渲染。
pub(crate) fn closure_ctx<'a>(context: &RenderContext<'a>) -> ClosureCtx<'a> {
    match (context.schema_state(), context.viewer()) {
        (Some(state), Some(viewer)) => ClosureCtx::for_render(
            context.validation_errors(),
            state,
            viewer,
            context.operation(),
            context.restore(),
        ),
        _ => ClosureCtx::with_validation("", None, context.validation_errors()),
    }
}
