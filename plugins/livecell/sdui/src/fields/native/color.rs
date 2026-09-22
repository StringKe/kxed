//! 颜色选择器。它没有日期字段那套模式切换，只是带 kxed-color-input 槽位的原生控件。

use crate::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::{Html, HtmlInput, ToHtml};

pub struct ColorPicker {
    pub(super) field: Field,
    value: Closure<String>,
}

impl ColorPicker {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::COLOR_INPUT),
            value: Closure::value(String::new()),
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let (prepared, value) = self.field.bind(&self.value, context);
        let input = HtmlInput::new()
            .with_attributes(prepared.control_attributes())
            .id(&prepared.name)
            .r#type("color")
            .name(&prepared.name)
            .value(&value)
            .class(ElementKind::COLOR_INPUT.default_classes());
        prepared.wrap(input.to_html(), FieldChrome::Input, None)
    }
}

field_builders!(ColorPicker);
