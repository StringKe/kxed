//! 页面外壳、表单状态和仪表盘不绑定业务 service，可由不同应用层复用。

mod chrome;
mod dashboard;
mod form;
#[cfg(test)]
mod tests;

pub use chrome::{page_message, ResourcePage};
pub use dashboard::Dashboard;
pub use form::{render_form, FormState};

use crate::schema::ClosureCtx;
use crate::RenderContext;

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
    .localized(*context)
}
