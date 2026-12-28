use super::error_row;
use crate::sdui::schema::{ClosureCtx, SchemaComponent};
use crate::sdui::{
    Autocomplete, Cascader, Checkbox, Chip, ColorPicker, DatePicker, MaskInput, Mentions,
    NumberInput, PinInput, SegmentedControl, Select, Size, TagsInput, TextInput, Textarea, Toggle,
    Transfer, TreeNode, TreeSelect, TreeState,
};

pub(super) fn boxed(field: impl SchemaComponent) -> Box<dyn SchemaComponent> {
    Box::new(field)
}

fn sized(size: Size) -> Vec<(&'static str, Box<dyn SchemaComponent>)> {
    let tree = TreeState::new("folders", Vec::<TreeNode>::new());
    vec![
        ("TextInput", boxed(TextInput::make("title").size(size))),
        ("Textarea", boxed(Textarea::make("body").size(size))),
        ("Select", boxed(Select::make("status").size(size))),
        ("NumberInput", boxed(NumberInput::make("qty").size(size))),
        ("DatePicker", boxed(DatePicker::make("due").size(size))),
        (
            "DatePicker::calendar",
            boxed(DatePicker::make("due").calendar().size(size)),
        ),
        ("ColorPicker", boxed(ColorPicker::make("tint").size(size))),
        ("TagsInput", boxed(TagsInput::make("tags").size(size))),
        ("PinInput", boxed(PinInput::make("code").size(size))),
        (
            "MaskInput",
            boxed(MaskInput::make("phone", "999-9999").size(size)),
        ),
        ("Autocomplete", boxed(Autocomplete::make("city").size(size))),
        ("Mentions", boxed(Mentions::make("note").size(size))),
        ("Cascader", boxed(Cascader::make("region").size(size))),
        ("Transfer", boxed(Transfer::make("members").size(size))),
        (
            "TreeSelect",
            boxed(TreeSelect::make("folder", &tree).size(size)),
        ),
        (
            "SegmentedControl",
            boxed(SegmentedControl::make("plan").size(size)),
        ),
        ("Checkbox", boxed(Checkbox::make("agree").size(size))),
        ("Toggle", boxed(Toggle::make("active").size(size))),
        ("Chip", boxed(Chip::make("starred").size(size))),
    ]
}

fn render(field: &dyn SchemaComponent) -> String {
    crate::sdui::render_to_string(|sink| field.render_schema(&ClosureCtx::empty(), sink))
}

#[test]
fn every_field_writes_its_size_on_the_field_wrapper() {
    for (size, token) in [(Size::Xs, "xs"), (Size::Md, "md"), (Size::Lg, "lg")] {
        for (name, field) in sized(size) {
            let html = render(field.as_ref());
            let (wrapper, inner) = html.split_once('>').expect("field wrapper tag");
            assert!(wrapper.contains("kxed-field"), "{name}: {wrapper}");
            let attribute = format!("data-kxed-size=\"{token}\"");
            assert!(wrapper.contains(&attribute), "{name}: {wrapper}");
            assert!(!inner.contains("data-kxed-size"), "{name}: {inner}");
        }
    }
}

#[test]
fn boolean_controls_mark_the_error_on_the_sized_field_wrapper() {
    let fields = [
        (
            "agree",
            boxed(Checkbox::make("agree").size(Size::Md).error("Required")),
        ),
        (
            "active",
            boxed(Toggle::make("active").size(Size::Md).error("Required")),
        ),
    ];
    for (name, field) in fields {
        let html = render(field.as_ref());
        let (wrapper, inner) = html.split_once('>').expect("field wrapper tag");
        assert!(
            !error_row(inner, name).contains(" hidden"),
            "{name}: {inner}"
        );
        assert!(
            wrapper.contains("data-kxed-size=\"md\""),
            "{name}: {wrapper}"
        );
        assert!(inner.contains("aria-invalid=\"true\""), "{name}: {inner}");
    }
}

#[test]
fn the_default_size_writes_no_attribute() {
    for (name, field) in sized(Size::Sm) {
        let html = render(field.as_ref());
        assert!(html.contains("kxed-field"), "{name}: {html}");
        assert!(!html.contains("data-kxed-size"), "{name}: {html}");
    }
}
