//! Chip 字段：单个布尔值的药丸控件。
//! 渲染与 Checkbox 同构，一个原生 checkbox 加字段自带的 label；药丸画在 label 上，说明与错误留在药丸外，选中态由 CSS 在 label 文字前插入对勾字形，不需要额外的浏览器脚本。

use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    ChoiceControlKind, Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{write_void_el, AttrBagExt, Lazy, RenderSink, Style};

mod group;

pub use group::{ChipGroup, ChipOption};

#[cfg(test)]
mod tests;

const CHIP_FIELD: ElementKind = ElementKind::new("kxed-chip-field");
const CHIP_SINGLE: ElementKind = ElementKind::new("kxed-chip-single");

fn chip_style() -> Style {
    crate::sdui::style!(file: "assets/chip.css")
}

pub struct Chip {
    pub(super) field: Field,
    checked: Closure<bool>,
}

impl Chip {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, CHIP_FIELD);
        field.assets = std::mem::take(&mut field.assets).styles([chip_style()]);
        Self {
            field,
            checked: Closure::value(false),
        }
    }

    pub fn checked(mut self, checked: impl IntoClosure<bool>) -> Self {
        self.checked = checked.into_closure();
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, checked) = self.field.bind_bool(&self.checked, ctx);
        let mut attrs = prepared
            .choice_control_attributes(ChoiceControlKind::Checkbox)
            .class("kxed-sr-only")
            .id(&prepared.name)
            .attr("type", "checkbox")
            .name(&prepared.name);
        if checked {
            attrs = attrs.boolean("checked", true);
        }
        prepared.wrap(
            Lazy(|s: &mut crate::RenderSink<'_>| write_void_el(s.buf, "input", &attrs)),
            FieldChrome::Boolean,
            Some(CHIP_SINGLE.default_classes()),
            sink,
        );
    }
}

field_builders!(Chip);
