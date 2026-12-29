//! ChipGroup 字段：一组药丸，`multiple()` 切换 checkbox/radio 语义，与 Chip 共用同一套 `assets/chip.css` 外观。

use super::{CHIP_FIELD, chip_style};
use crate::sdui::fields::choice::{option_input_attributes, required_group};
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure,
    field::{Field, FieldChrome},
    field_api::field_builders,
};
use crate::sdui::{AttrBag, AttrBagExt, PreEscaped, RenderSink, view};

const CHIP_GROUP: ElementKind = ElementKind::new("kxed-chip-group");
const CHIP_TEXT: ElementKind = ElementKind::new("kxed-chip-text");

pub struct ChipOption {
    value: Closure<String>,
    label: Closure<String>,
    disabled: Closure<bool>,
}

impl ChipOption {
    pub fn new(value: impl IntoClosure<String>, label: impl IntoClosure<String>) -> Self {
        Self {
            value: value.into_closure(),
            label: label.into_closure(),
            disabled: Closure::value(false),
        }
    }

    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
    }
}

pub struct ChipGroup {
    pub(super) field: Field,
    value: Option<Closure<String>>,
    values: Closure<Vec<String>>,
    options: Vec<ChipOption>,
    multiple: Closure<bool>,
}

impl ChipGroup {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, CHIP_FIELD);
        field.assets = std::mem::take(&mut field.assets).styles([chip_style()]);
        Self {
            field,
            value: None,
            values: Closure::value(Vec::new()),
            options: Vec::new(),
            multiple: Closure::value(false),
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = Some(value.into_closure());
        self
    }

    pub fn values(mut self, values: impl IntoClosure<Vec<String>>) -> Self {
        self.values = values.into_closure();
        self
    }

    pub fn options(mut self, options: impl IntoIterator<Item = ChipOption>) -> Self {
        let options: Vec<_> = options.into_iter().collect();
        self.field
            .label_options(options.iter().map(|option| (&option.value, &option.label)));
        self.options.extend(options);
        self
    }

    pub fn multiple(self) -> Self {
        self.multiple_if(true)
    }

    pub fn multiple_if(mut self, multiple: impl IntoClosure<bool>) -> Self {
        self.multiple = multiple.into_closure();
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, selected) = self.field.bind_choice_values(
            ctx,
            |ctx| self.multiple.get(ctx),
            |ctx| self.declared_values(ctx),
        );
        let multiple = self.multiple.get(&prepared.ctx());
        let items = {
            let ctx = prepared.ctx();
            let mut items = Vec::with_capacity(self.options.len());
            for (index, option) in self.options.iter().enumerate() {
                let id = format!("{}-{index}", prepared.name);
                let value = option.value.get(&ctx);
                let label = option.label.get(&ctx);
                let mut input_attrs = option_input_attributes(&prepared, multiple)
                    .class("kxed-sr-only")
                    .id(&id)
                    .attr("type", if multiple { "checkbox" } else { "radio" })
                    .name(&prepared.name)
                    .attr("value", &value);
                if multiple {
                    input_attrs = input_attrs.data("livecell-value", "array");
                }
                if selected.iter().any(|item| item == &value) {
                    input_attrs = input_attrs.boolean("checked", true);
                }
                if option.disabled.get(&ctx) {
                    input_attrs = input_attrs.boolean("disabled", true);
                }
                let item_attrs = AttrBag::new()
                    .class(CHIP_FIELD.default_classes())
                    .attr("for", &id)
                    .data("livecell-key", format!("option:{}:{value}", prepared.name));
                items.push((item_attrs, input_attrs, label));
            }
            if multiple {
                prepared.register_options(self.options.iter().map(|option| option.value.get(&ctx)));
            }
            items
        };
        let group_attrs = prepared
            .labelled(AttrBag::new())
            .class(CHIP_GROUP.default_classes());
        let (group_attrs, note) = required_group(&prepared, group_attrs, multiple);
        let text_class = CHIP_TEXT.default_classes();
        prepared.wrap(
            view! {
                <div ..group_attrs>
                    @for (idx, (item_attrs, input_attrs, label)) in items.iter().enumerate() key=idx {
                        <label ..item_attrs>
                            <input ..input_attrs>
                            <span class=text_class>{label.as_str()}</span>
                        </label>
                    }
                </div>
                {PreEscaped(note.as_str())}
            },
            FieldChrome::Group,
            None,
            sink,
        );
    }

    /// 合并视图没有取值时的 default：多选读 `values`，单选读 `value`。
    fn declared_values(&self, ctx: &ClosureCtx<'_>) -> Vec<String> {
        if self.multiple.get(ctx) {
            return self.values.get(ctx);
        }
        self.value
            .as_ref()
            .map(|value| vec![value.get(ctx)])
            .unwrap_or_default()
    }
}

field_builders!(ChipGroup);
