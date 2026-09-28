//! SegmentedControl 字段：单选分段控件，视觉是共享底槽的一组选项按钮。
//! 与 ToggleButtons 同源，都是原生 radio 组 + CSS 相邻兄弟选择器点亮选中项，
//! 区别在共享底槽、每项可选图标与等宽/尺寸两个排版变体。

use crate::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure, Size,
};
use crate::{Html, HtmlDiv, HtmlInput, HtmlLabel, HtmlSpan, Style, ToHtml};

#[cfg(test)]
mod tests;

const SEGMENTED: ElementKind = ElementKind::new("kxed-segmented");
const SEGMENTED_ITEM: ElementKind = ElementKind::new("kxed-segmented-item");
const SEGMENTED_ICON: ElementKind = ElementKind::new("kxed-segmented-icon");
const SEGMENTED_FULL_WIDTH: ElementKind = ElementKind::new("kxed-segmented-full-width");

fn segmented_style() -> Style {
    crate::style!(file: "assets/segmented.css")
}

pub struct SegmentedOption {
    value: Closure<String>,
    label: Closure<String>,
    icon: Option<Closure<Html>>,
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
    pub fn icon(mut self, icon: impl IntoClosure<Html>) -> Self {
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
    size: Option<Size>,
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
            size: None,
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

    pub fn size(mut self, size: Size) -> Self {
        self.size = Some(size);
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let (prepared, value) = self.field.bind(&self.value, context);
        let ctx = prepared.ctx();
        let mut options = Vec::with_capacity(self.options.len());
        for (index, option) in self.options.iter().enumerate() {
            let id = format!("{}-{index}", prepared.name);
            let opt_value = option.value.get(&ctx);
            let mut input = HtmlInput::new()
                .with_attributes(prepared.control_attributes())
                .class("kxed-sr-only")
                .id(&id)
                .r#type("radio")
                .name(&prepared.name)
                .value(&opt_value);
            if value == opt_value {
                input = input.checked();
            }
            if option.disabled.get(&ctx) {
                input = input.disabled();
            }
            let mut content = HtmlSpan::new().class(SEGMENTED_ITEM.default_classes());
            if let Some(icon) = &option.icon {
                content = content.child(
                    HtmlSpan::new()
                        .class(SEGMENTED_ICON.default_classes())
                        .aria("hidden", "true")
                        .child(icon.get(&ctx)),
                );
            }
            content = content.child(Html::text(&option.label.get(&ctx)));
            let item = HtmlLabel::new()
                .r#for(&id)
                .data(
                    "livecell-key",
                    format!("option:{}:{opt_value}", prepared.name),
                )
                .child(input)
                .child(content);
            options.push(item.to_html());
        }
        let mut group = HtmlDiv::new().class(SEGMENTED.default_classes());
        if self.full_width.get(&ctx) {
            group = group.class(SEGMENTED_FULL_WIDTH.default_classes());
        }
        if let Some(size) = self.size {
            group = group.data("kxed-size", size_token(size));
        }
        prepared.wrap(group.children(options).to_html(), FieldChrome::Group, None)
    }
}

fn size_token(size: Size) -> &'static str {
    match size {
        Size::Small => "sm",
        Size::Medium => "md",
        Size::Large => "lg",
    }
}

field_builders!(SegmentedControl);
