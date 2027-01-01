//! SegmentedControl 字段：单选分段控件，视觉是共享底槽的一组选项按钮。
//! 与 ToggleButtons 同源，都是原生 radio 组 + CSS 相邻兄弟选择器点亮选中项，区别在共享底槽、每项可选图标与等宽/尺寸两个排版变体。

use super::choice::{option_input_attributes, required_group};
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure,
    field::{Field, FieldChrome},
    field_api::field_builders,
};
use crate::sdui::{AttrBag, AttrBagExt, PreEscaped, RenderSink, Style, view};

#[cfg(test)]
mod tests;

const SEGMENTED: ElementKind = ElementKind::new("kxed-segmented");
/// 字段类名落在每个隐藏的 radio 上，不能与底槽同名：底槽的高度会把 radio 撑出滚动区，点选时聚焦把整组选项滚歪。
const SEGMENTED_INPUT: ElementKind = ElementKind::new("kxed-segmented-input");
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
        let mut field = Field::new(name, SEGMENTED_INPUT);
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
        let options: Vec<_> = options.into_iter().collect();
        self.field
            .label_options(options.iter().map(|option| (&option.value, &option.label)));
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
        let base_attrs = option_input_attributes(&prepared, false);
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
                let key = format!("option:{}:{opt_value}", prepared.name);
                let label_attrs = AttrBag::new().attr("for", &id).data("livecell-key", &key);
                (key, label_attrs, input, icon, label_text)
            })
            .collect();
        let mut group = prepared
            .labelled(AttrBag::new())
            .class(SEGMENTED.default_classes());
        if self.full_width.get(&ctx) {
            group = group.class(SEGMENTED_FULL_WIDTH.default_classes());
        }
        let (group, _) = required_group(&prepared, group, false);
        prepared.wrap(
            view! {
                <div ..group>
                    @for (key, label_attrs, input, icon, label_text) in &resolved key=key.as_str() {
                        <label ..label_attrs>
                            <input ..input>
                            <span class={SEGMENTED_ITEM.default_classes()}>
                                {icon.as_ref().map(|icon| view! {
                                    <span class={SEGMENTED_ICON.default_classes()} aria-hidden="true">{icon}</span>
                                })}
                                {label_text}
                            </span>
                        </label>
                    }
                </div>
            },
            FieldChrome::Group,
            None,
            sink,
        );
    }
}

field_builders!(SegmentedControl);
