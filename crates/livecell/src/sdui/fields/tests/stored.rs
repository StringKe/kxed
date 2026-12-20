//! 全部读声明值的字段共用 `Field::bind` 合同：合并视图里已有取值时以它为准，声明的 value、values、checked、items、entries、blocks 只是 default。

use crate::sdui::schema::ClosureCtx;
use crate::sdui::{
    Builder, BuilderBlock, Checkbox, CheckboxList, CheckboxOption, CodeEditor, ColorPicker,
    DatePicker, DateTimePicker, Hidden, KeyValue, KeyValueEntry, MarkdownEditor, NumberInput,
    Radio, RadioOption, RenderOperation, Repeater, RepeaterItem, RichText, Schema, SchemaComponent,
    SchemaComponentExt, Select, SelectOption, Slider, TagsInput, TextInput, Textarea, TimePicker,
    Toggle, ToggleButtonOption, ToggleButtons, Viewer,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const STORED: &str = "stored-v";
const DECLARED: &str = "declared-v";

type Render = Box<dyn Fn(&Value) -> String>;

/// 文本类字段比对取值是否出现；选项类比对哪个选项被选中；布尔类比对是否勾选。
enum Probe {
    Text(&'static str, &'static str),
    Choice,
    Flag,
}

fn renderer(component: impl SchemaComponent) -> Render {
    Box::new(move |state| {
        let errors = BTreeMap::new();
        let viewer = Viewer::anonymous();
        let ctx = ClosureCtx::for_render(&errors, state, &viewer, RenderOperation::Direct, false);
        component.render_schema_to_string(&ctx)
    })
}

fn control_tags(html: &str) -> impl Iterator<Item = &str> {
    html.split('<')
        .filter(|tag| {
            tag.starts_with("input") || tag.starts_with("option") || tag.starts_with("button")
        })
        .map(|tag| tag.split('>').next().unwrap_or(tag))
}

fn marked(tag: &str) -> bool {
    tag.contains("aria-selected=\"true\"")
        || tag
            .split_whitespace()
            .any(|token| matches!(token.trim_end_matches('/'), "checked" | "selected"))
}

fn chosen(html: &str, value: &str) -> bool {
    let input_value = format!(" value=\"{value}\"");
    let option_value = format!(" data-kxed-value=\"{value}\"");
    control_tags(html)
        .any(|tag| (tag.contains(&input_value) || tag.contains(&option_value)) && marked(tag))
}

fn flagged(html: &str) -> bool {
    control_tags(html).any(marked)
}

fn document(text: &str) -> Value {
    json!({"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": text}]}]})
}

fn rows() -> Vec<(&'static str, Value, Render, Probe)> {
    let entry = KeyValueEntry::new("declared-k", DECLARED);
    let item =
        RepeaterItem::make(DECLARED).schema(Schema::new().component(TextInput::make("email")));
    vec![
        (
            "TextInput",
            json!(STORED),
            renderer(TextInput::make("f").value(DECLARED)),
            Probe::Text(STORED, DECLARED),
        ),
        (
            "Textarea",
            json!(STORED),
            renderer(Textarea::make("f").value(DECLARED)),
            Probe::Text(STORED, DECLARED),
        ),
        (
            "NumberInput",
            json!(4242),
            renderer(NumberInput::make("f").value("1717")),
            Probe::Text("4242", "1717"),
        ),
        (
            "Hidden",
            json!(STORED),
            renderer(Hidden::make("f").value(DECLARED)),
            Probe::Text(STORED, DECLARED),
        ),
        (
            "Slider",
            json!("42"),
            renderer(Slider::make("f").value("17")),
            Probe::Text("value=\"42\"", "value=\"17\""),
        ),
        (
            "ColorPicker",
            json!("#aa0000"),
            renderer(ColorPicker::make("f").value("#00bb00")),
            Probe::Text("#aa0000", "#00bb00"),
        ),
        (
            "DatePicker",
            json!("2031-02-03"),
            renderer(DatePicker::make("f").value("2020-01-01")),
            Probe::Text("2031-02-03", "2020-01-01"),
        ),
        (
            "DateTimePicker",
            json!("2031-02-03T09:15"),
            renderer(DateTimePicker::make("f").value("2020-01-01T18:45")),
            Probe::Text("2031-02-03T09:15", "2020-01-01T18:45"),
        ),
        (
            "TimePicker",
            json!("09:15"),
            renderer(TimePicker::make("f").value("18:45")),
            Probe::Text("09:15", "18:45"),
        ),
        (
            "RichText",
            document(STORED),
            renderer(RichText::make("f").value(document(DECLARED))),
            Probe::Text(STORED, DECLARED),
        ),
        (
            "MarkdownEditor",
            json!(STORED),
            renderer(MarkdownEditor::make("f").value(DECLARED)),
            Probe::Text(STORED, DECLARED),
        ),
        (
            "CodeEditor",
            json!(STORED),
            renderer(CodeEditor::make("f").value(DECLARED)),
            Probe::Text(STORED, DECLARED),
        ),
        (
            "Checkbox",
            json!(false),
            renderer(Checkbox::make("f").checked(true)),
            Probe::Flag,
        ),
        (
            "Toggle",
            json!(false),
            renderer(Toggle::make("f").checked(true)),
            Probe::Flag,
        ),
        (
            "Radio",
            json!(STORED),
            renderer(
                Radio::make("f")
                    .options([
                        RadioOption::new(STORED, "S"),
                        RadioOption::new(DECLARED, "D"),
                    ])
                    .value(DECLARED),
            ),
            Probe::Choice,
        ),
        (
            "Select",
            json!(STORED),
            renderer(
                Select::make("f")
                    .options([
                        SelectOption::new(STORED, "S"),
                        SelectOption::new(DECLARED, "D"),
                    ])
                    .value(DECLARED),
            ),
            Probe::Choice,
        ),
        (
            "Select multiple",
            json!([STORED]),
            renderer(
                Select::make("f")
                    .options([
                        SelectOption::new(STORED, "S"),
                        SelectOption::new(DECLARED, "D"),
                    ])
                    .multiple()
                    .values([DECLARED]),
            ),
            Probe::Choice,
        ),
        (
            "ToggleButtons",
            json!(STORED),
            renderer(
                ToggleButtons::make("f")
                    .options([
                        ToggleButtonOption::new(STORED, "S"),
                        ToggleButtonOption::new(DECLARED, "D"),
                    ])
                    .value(DECLARED),
            ),
            Probe::Choice,
        ),
        (
            "ToggleButtons multiple",
            json!([STORED]),
            renderer(
                ToggleButtons::make("f")
                    .options([
                        ToggleButtonOption::new(STORED, "S"),
                        ToggleButtonOption::new(DECLARED, "D"),
                    ])
                    .values(vec![DECLARED.to_string()])
                    .multiple(),
            ),
            Probe::Choice,
        ),
        (
            "CheckboxList",
            json!([STORED]),
            renderer(
                CheckboxList::make("f")
                    .options([
                        CheckboxOption::new(STORED, "S"),
                        CheckboxOption::new(DECLARED, "D"),
                    ])
                    .values([DECLARED]),
            ),
            Probe::Choice,
        ),
        (
            "TagsInput",
            json!([STORED]),
            renderer(TagsInput::make("f").tags([DECLARED])),
            Probe::Text(STORED, DECLARED),
        ),
        (
            "KeyValue",
            json!([{"key": "stored-k", "value": STORED}]),
            renderer(KeyValue::make("f").entries([entry])),
            Probe::Text(STORED, DECLARED),
        ),
        (
            "Repeater",
            json!([{"id": STORED, "email": "x@y.z"}]),
            renderer(Repeater::make("f").items([item])),
            Probe::Text(STORED, DECLARED),
        ),
        (
            "Builder",
            json!([{"id": STORED, "kind": "hero"}]),
            renderer(Builder::make("f").blocks([BuilderBlock::make(DECLARED, "hero")])),
            Probe::Text(STORED, DECLARED),
        ),
    ]
}

#[test]
fn every_field_prefers_the_merged_view_and_falls_back_to_its_declared_default() {
    for (field, stored, render, probe) in rows() {
        let with_store = render(&json!({ "f": stored }));
        let without_store = render(&json!({}));
        match probe {
            Probe::Text(stored, declared) => {
                assert!(
                    with_store.contains(stored) && !with_store.contains(declared),
                    "{field} 应以合并视图为准\n{with_store}"
                );
                assert!(
                    without_store.contains(declared),
                    "{field} 没有取值时应渲染声明的 default\n{without_store}"
                );
            }
            Probe::Choice => {
                assert!(
                    chosen(&with_store, STORED) && !chosen(&with_store, DECLARED),
                    "{field} 应以合并视图为准\n{with_store}"
                );
                assert!(
                    chosen(&without_store, DECLARED) && !chosen(&without_store, STORED),
                    "{field} 没有取值时应选中声明的 default\n{without_store}"
                );
            }
            Probe::Flag => {
                assert!(
                    !flagged(&with_store),
                    "{field} 应以合并视图为准\n{with_store}"
                );
                assert!(
                    flagged(&without_store),
                    "{field} 没有取值时应勾选声明的 default\n{without_store}"
                );
            }
        }
    }
}

#[test]
fn an_empty_stored_selection_clears_the_declared_default() {
    let html = renderer(
        CheckboxList::make("f")
            .options([CheckboxOption::new(DECLARED, "D")])
            .values([DECLARED]),
    )(&json!({"f": []}));
    assert!(!chosen(&html, DECLARED), "{html}");
}
