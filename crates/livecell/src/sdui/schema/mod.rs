mod binding;
mod closure;
pub mod condition;
pub mod dehydrate;
pub(crate) mod derived;
pub mod field;
pub mod field_api;
pub(crate) mod nested;
mod nodes;
pub mod prepared;
pub mod state_attrs;
mod theme;
pub mod validation;

pub use binding::LiveBinding;
pub use closure::{Closure, ClosureCtx, IntoClosure};
pub use condition::Condition;
pub use dehydrate::{Dehydrate, Dehydrator, TextTransform};
pub use field::{AsField, ColumnSpan, Field, FieldChrome, FieldSlots, OptionsTrigger};
pub use nodes::{
    IntoSchema, Schema, SchemaComponent, SchemaComponentExt, SchemaNode, SchemaSource,
};
pub use prepared::{ChoiceControlKind, PreparedField};
pub use state_attrs::{
    StateAttributes, StateAttrs, StateTrigger, CLASS_ATTRIBUTE, DIRTY_ATTRIBUTE, LOADING_ATTRIBUTE,
    OFFLINE_ATTRIBUTE, TARGET_ATTRIBUTE,
};
pub use theme::{Color, ElementKind, IconPosition, Size, Surface, ThemeMode, Variant};
pub use validation::{Rule, Validator};

/// 为实现 `render_with_context(&self, &ClosureCtx<'_>, &mut RenderSink<'_>)` 的 SDUI 组件统一生成 `RenderSsr`、`SchemaComponent` 与便捷渲染方法。
macro_rules! impl_schema_render {
    ($($component:ty),+ $(,)?) => {$(
        impl $component {
            pub fn render(&self, sink: &mut crate::sdui::RenderSink<'_>) {
                self.render_with_context(&crate::sdui::ClosureCtx::empty(), sink);
            }

            pub fn render_to_string(&self) -> String {
                crate::sdui::render_to_string(|sink| self.render(sink))
            }
        }

        impl crate::sdui::RenderSsr for $component {
            fn render_to(&self, sink: &mut crate::sdui::RenderSink<'_>) {
                self.render_with_context(&crate::sdui::ClosureCtx::empty(), sink);
            }
        }

        impl crate::sdui::schema::SchemaComponent for $component {
            fn render_schema(
                &self,
                ctx: &crate::sdui::ClosureCtx<'_>,
                sink: &mut crate::sdui::RenderSink<'_>,
            ) {
                self.render_with_context(ctx, sink);
            }
        }
    )+};
}
pub(crate) use impl_schema_render;

impl SchemaComponent for crate::PreEscaped<String> {
    fn render_schema(&self, _ctx: &ClosureCtx<'_>, sink: &mut crate::RenderSink<'_>) {
        sink.buf.push_raw(self.as_str());
    }
}
