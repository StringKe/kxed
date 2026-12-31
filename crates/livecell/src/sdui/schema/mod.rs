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
mod projection;
mod reactivity;
mod section_actions;
mod slot;
mod source;
pub mod state_attrs;
mod theme;
pub mod validation;

pub use binding::LiveBinding;
pub use closure::{Closure, ClosureCtx, IntoClosure};
pub(crate) use closure::{lookup, shape};
pub use condition::Condition;
pub use dehydrate::{Dehydrate, Dehydrator, TextTransform};
pub use field::{AsField, ColumnSpan, Field, FieldChrome, FieldSlots, OptionsTrigger};
pub use nodes::{Schema, SchemaComponent, SchemaComponentExt, SchemaNode};
pub use prepared::{ChoiceControlKind, PreparedField};
pub use reactivity::{
    AsyncFieldHook, FieldHookError, FieldMutations, FieldReactivity, FieldUpdateCtx,
    FieldUpdateInput, IntoFieldHookOutcome, IntoFieldMutationsOutcome, SyncFieldHook,
};
pub(crate) use reactivity::{FieldMutationOp, is_blank_value, resolve_sibling};
pub(crate) use section_actions::SectionActions;
pub(crate) use slot::render_wrapped_slot;
pub use slot::{
    ClosureMarker, ComponentMarker, IntoSchemaSlot, OptionMarker, SchemaSlot, SliceMarker,
    TextMarker, TupleMarker,
};
pub use source::{IntoSchema, SchemaSource};
pub use state_attrs::{
    CLASS_ATTRIBUTE, DIRTY_ATTRIBUTE, LOADING_ATTRIBUTE, OFFLINE_ATTRIBUTE, StateAttributes,
    StateAttrs, StateTrigger, TARGET_ATTRIBUTE,
};
pub use theme::{
    Color, ElementKind, IconPosition, PositionDefault, Size, Surface, ThemeMode, Variant,
};
pub use validation::{Rule, Validator};

macro_rules! impl_schema_render {
    (view $($component:ty),+ $(,)?) => {
        crate::sdui::schema::impl_schema_render!(@impl [this, ctx, sink] {
            sink.render(this.view(ctx));
        } $($component),+);
    };
    ($($component:ty),+ $(,)?) => {
        crate::sdui::schema::impl_schema_render!(@impl [this, ctx, sink] {
            this.render_with_context(ctx, sink);
        } $($component),+);
    };
    (@impl [$this:ident, $ctx:ident, $sink:ident] $body:block $($component:ty),+) => {$(
        impl $component {
            pub fn render_to_string(&self) -> String {
                crate::RenderSsrExt::render_to_string(self)
            }
        }

        impl crate::RenderSsr for $component {
            fn render_to(&self, sink: &mut crate::RenderSink<'_>) {
                crate::sdui::SchemaComponent::render_schema(self, &crate::sdui::ClosureCtx::empty(), sink);
            }
        }

        impl crate::sdui::schema::SchemaComponent for $component {
            fn render_schema(&self, $ctx: &crate::sdui::ClosureCtx<'_>, $sink: &mut crate::RenderSink<'_>) {
                let $this = self;
                $body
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
