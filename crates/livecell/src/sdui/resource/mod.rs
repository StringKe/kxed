//! 页面外壳、表单状态和仪表盘不绑定业务 service，可由不同应用层复用。

mod chrome;
mod dashboard;
mod form;
mod header;
#[cfg(test)]
mod tests;

pub use chrome::{ResourcePage, page_message};
pub use dashboard::Dashboard;
#[cfg(feature = "fly")]
pub(crate) use form::render_fields;
pub use form::{FieldChange, FormChangeCtx, FormState, SchemaEventOutcome, render_form};

use crate::sdui::RenderCtx;
use crate::sdui::schema::ClosureCtx;

/// runtime 的 `RenderCtx` 转成 schema 求值上下文。`SchemaRender::render` 按值收组件，仪表盘的 widget 存在 `self` 里搬不走，因此这里直接取一次上下文再逐块渲染。
pub(crate) fn closure_ctx<'a>(ctx: &RenderCtx<'a>) -> ClosureCtx<'a> {
    match (ctx.peek_schema_state(), ctx.viewer()) {
        (Some(state), Some(viewer)) => ClosureCtx::for_render(
            ctx.validation_errors(),
            state,
            viewer,
            ctx.operation(),
            ctx.is_recovery_enabled(),
        ),
        _ => ClosureCtx::with_validation("", None, ctx.validation_errors()),
    }
    .with_page_language(*ctx)
}
