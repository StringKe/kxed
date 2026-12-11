use crate::sdui::{ClosureCtx, Html, RenderCtx, SchemaComponent};

/// runtime 层的 `RenderCtx` 不认识 schema 类型，schema 层用扩展 trait 补上产品组件的求值入口。求值内核 `ClosureCtx` 与主题槽位同属 schema 层，这条边界让 runtime 不必反向依赖字段与布局类型。
pub trait SchemaRender {
    fn render<C: SchemaComponent>(&self, component: C) -> Html;
}

impl SchemaRender for RenderCtx<'_> {
    fn render<C: SchemaComponent>(&self, component: C) -> Html {
        let ctx = match (self.schema_state(), self.viewer()) {
            (Some(state), Some(viewer)) => ClosureCtx::for_render(
                self.validation_errors(),
                state,
                viewer,
                self.operation(),
                self.is_recovery_enabled(),
            ),
            _ => ClosureCtx::with_validation("", None, self.validation_errors()),
        }
        .with_page_language(*self)
        .with_render_ctx(self);
        component.render_schema(&ctx)
    }
}
