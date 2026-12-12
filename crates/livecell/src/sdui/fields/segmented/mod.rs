//! SegmentedControl 字段：单选分段控件，视觉是共享底槽的一组选项按钮。
//! 与 ToggleButtons 同源，都是原生 radio 组 + CSS 相邻兄弟选择器点亮选中项，区别在共享底槽、每项可选图标与等宽/尺寸两个排版变体。

use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    ChoiceControlKind, Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{
    write_el, write_void_el, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr, Style,
};

#[cfg(test)]
mod tests;

const SEGMENTED: ElementKind = ElementKind::new("kxed-segmented");
const SEGMENTED_ITEM: ElementKind = ElementKind::new("kxed-segmented-item");
const SEGMENTED_ICON: ElementKind = ElementKind::new("kxed-segmented-icon");
const SEGMENTED_FULL_WIDTH: ElementKind = ElementKind::new("kxed-segmented-full-width");

fn segmented_style() -> Style {
    crate::sdui::style!(file: "assets/segmented.css")
}

pub struct SegmentedOption {
    value: Closure<String>,
    label: Closure<String>,
    icon: Option<Closure<PreEscaped<String>>>,
    disabled: Closure<bool>,
}

impl SegmentedOption {
    pub fn new(value: impl IntoClosure<String>, label: impl IntoClosure<String>) -> Self {
        Self {
            value: value.into_closure(),
            label: label.into_closure(),
            icon: None,
            disabled: Closure::value(false),
        }
    }

    /// 排在文案之前的图标，对辅助技术隐藏。
    pub fn icon(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.icon = Some(icon.into_closure());
        self
    }

    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
    }
}

pub struct SegmentedControl {
    pub(super) field: Field,
    value: Closure<String>,
    options: Vec<SegmentedOption>,
    full_width: Closure<bool>,
}

impl SegmentedControl {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, SEGMENTED);
        field.assets = std::mem::take(&mut field.assets).styles([segmented_style()]);
        Self {
            field,
            value: Closure::value(String::new()),
            options: Vec::new(),
            full_width: Closure::value(false),
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    pub fn options(mut self, options: impl IntoIterator<Item = SegmentedOption>) -> Self {
        self.options.extend(options);
        self
    }

    /// 各项均分整行宽度，而不是按文案自然宽度排布。
    pub fn full_width(self) -> Self {
        self.full_width_if(true)
    }

    pub fn full_width_if(mut self, full: impl IntoClosure<bool>) -> Self {
        self.full_width = full.into_closure();
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, value) = self.field.bind(&self.value, ctx);
        let ctx = prepared.ctx();
        let base_attrs = prepared.choice_control_attributes(ChoiceControlKind::Radio);
        let resolved: Vec<_> = self
            .options
            .iter()
            .enumerate()
            .map(|(index, option)| {
                let id = format!("{}-{index}", prepared.name);
                let opt_value = option.value.get(&ctx);
                let mut input = base_attrs
                    .clone()
                    .class("kxed-sr-only")
                    .id(&id)
                    .attr("type", "radio")
                    .name(&prepared.name)
                    .attr("value", &opt_value);
                if value == opt_value {
                    input = input.boolean("checked", true);
                }
                if option.disabled.get(&ctx) {
                    input = input.boolean("disabled", true);
                }
                let icon = option.icon.as_ref().map(|icon| icon.get(&ctx));
                let label_text = option.label.get(&ctx);
                let label_attrs = AttrBag::new()
                    .attr("for", &id)
                    .data(
                        "livecell-key",
                        format!("option:{}:{opt_value}", prepared.name),
                    );
                (label_attrs, input, icon, label_text)
            })
            .collect();
        let mut group = AttrBag::new().class(SEGMENTED.default_classes());
        if self.full_width.get(&ctx) {
            group = group.class(SEGMENTED_FULL_WIDTH.default_classes());
        }
        let item_attrs = AttrBag::new().class(SEGMENTED_ITEM.default_classes());
        let icon_attrs = AttrBag::new()
            .class(SEGMENTED_ICON.default_classes())
            .aria("hidden", "true");
        prepared.wrap(
            Lazy(|s: &mut crate::RenderSink<'_>| {
                write_el(s, "div", &group, |s| {
                    for (label_attrs, input, icon, label_text) in &resolved {
                        write_el(s, "label", label_attrs, |s| {
                            write_void_el(s.buf, "input", input);
                            write_el(s, "span", &item_attrs, |s| {
                                if let Some(icon) = icon {
                                    write_el(s, "span", &icon_attrs, |s| {
                                        icon.render_to(s);
                                    });
                                }
                                s.buf.push_escaped(label_text);
                            });
                        });
                    }
                });
            }),
            FieldChrome::Group,
            None,
            sink,
        );
    }
}

field_builders!(SegmentedControl);
