use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure,
    field::{AsField, Field},
    field_api::{
        field_alpine_builders, field_asset_builders, field_class_builders,
        field_input_attribute_builders, field_live_builders, field_visibility_builders,
    },
};
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, push_assets, view};

pub struct Hidden {
    pub(super) field: Field,
    value: Closure<String>,
}

impl AsField for Hidden {
    fn as_field(&self) -> &Field {
        &self.field
    }
}

impl Hidden {
    field_class_builders!();
    field_input_attribute_builders!();
    field_live_builders!();
    field_visibility_builders!();
    field_alpine_builders!();
    field_asset_builders!();

    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::INPUT),
            value: Closure::value(String::new()),
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.field.disabled = disabled.into_closure();
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, value) = self.field.bind(&self.value, ctx);
        prepared.lock();
        if !self.field.visible.get(&prepared.ctx()) {
            return;
        }
        let mut attrs = AttrBag::new();
        for (k, v) in prepared.control_attributes().entries() {
            if k == "data-livecell-restore" {
                continue;
            }
            match v {
                Some(val) => attrs = attrs.attr(k.clone(), val.clone()),
                None => attrs = attrs.bool_attr(k.clone(), true),
            }
        }
        attrs = attrs
            .id(&prepared.name)
            .attr("type", "hidden")
            .name(&prepared.name)
            .attr("value", value);
        push_assets(sink, &self.field.assets);
        sink.render(view! { <input ..attrs> });
    }
}
