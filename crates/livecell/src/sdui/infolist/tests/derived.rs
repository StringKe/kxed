//! 从表单取条目的合同：叫法与选项文字以表单为准，顺序由详情页决定，敏感与不可见字段不出条目。

use super::strip_kx_anchors;
use crate::sdui::infolist::{Infolist, TextEntry};
use crate::sdui::{
    CheckboxGroup, CheckboxList, CheckboxOption, ChipGroup, ChipOption, ClosureCtx, Radio,
    RadioOption, Schema, SegmentedControl, SegmentedOption, Select, SelectOption, TextInput,
    ToggleButtonOption, ToggleButtons,
};
use serde_json::{Value, json};

/// 渲染结果里的「叫法 -> 显示文字」，按出现顺序。
fn pairs(infolist: &Infolist) -> Vec<(String, String)> {
    let html = strip_kx_anchors(&infolist.render_to_string());
    let text = |fragment: &str| {
        let mut out = String::new();
        let mut inside_tag = false;
        for character in fragment.chars() {
            match character {
                '<' => inside_tag = true,
                '>' => inside_tag = false,
                other if !inside_tag => out.push(other),
                _ => {}
            }
        }
        out
    };
    html.split("<dt")
        .skip(1)
        .map(|chunk| {
            let (label, value) = chunk.split_once("</dt>").expect("dt closes");
            let label = label.split_once('>').expect("dt opens").1;
            let value = value.split_once("</dd>").expect("dd closes").0;
            (text(label), text(value))
        })
        .collect()
}

fn owned(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(label, value)| (label.to_string(), value.to_string()))
        .collect()
}

#[test]
fn every_choice_field_shows_its_option_label_instead_of_the_stored_value() {
    let form = Schema::new()
        .component(
            Select::make("mode")
                .label("Mode")
                .options([SelectOption::new("a", "Alpha")])
                .options_with(|ctx: &ClosureCtx<'_>| {
                    let current = ctx.get("mode").and_then(Value::as_str).unwrap_or_default();
                    vec![SelectOption::new(current, format!("Custom {current}"))]
                }),
        )
        .component(
            Select::make("sinks")
                .label("Sinks")
                .multiple()
                .options([SelectOption::new("1", "One"), SelectOption::new("2", "Two")]),
        )
        .component(
            Radio::make("tier")
                .label("Tier")
                .options([RadioOption::new("7", "Seven")]),
        )
        .component(
            Radio::make("paid")
                .label("Paid")
                .boolean_labels("Settled", "Open"),
        )
        .component(
            CheckboxList::make("events")
                .label("Events")
                .options([CheckboxOption::new("reg", "Register")])
                .groups([CheckboxGroup::new(
                    "Money",
                    [CheckboxOption::new("dep", "Deposit")],
                )]),
        )
        .component(
            ToggleButtons::make("size")
                .label("Size")
                .options([ToggleButtonOption::new("s", "Small")]),
        )
        .component(
            SegmentedControl::make("view")
                .label("View")
                .options([SegmentedOption::new("l", "List")]),
        )
        .component(
            ChipGroup::make("tag")
                .label("Tag")
                .options([ChipOption::new("h", "Hot")]),
        );
    let record = json!({
        "mode": "zeta", "sinks": ["2", "1"], "tier": 7, "paid": false,
        "events": ["dep", "reg"], "size": "s", "view": "l", "tag": "h"
    });

    assert_eq!(
        pairs(&Infolist::from_schema(record, form)),
        owned(&[
            ("Mode", "Custom zeta"),
            ("Sinks", "Two, One"),
            ("Tier", "Seven"),
            ("Paid", "Open"),
            ("Events", "Deposit, Register"),
            ("Size", "Small"),
            ("View", "List"),
            ("Tag", "Hot"),
        ])
    );
}

#[test]
fn a_value_outside_the_options_stays_readable_and_a_missing_one_is_a_placeholder() {
    let form = || {
        Schema::new().component(
            Select::make("mode")
                .label("Mode")
                .options([SelectOption::new("a", "Alpha")]),
        )
    };

    let retired = Infolist::from_schema(json!({"mode": "retired"}), form());
    assert_eq!(pairs(&retired), owned(&[("Mode", "retired")]));
    let missing = Infolist::from_schema(json!({"mode": null}), form());
    assert_eq!(
        pairs(&missing),
        owned(&[("Mode", crate::sdui::display::EMPTY_TEXT)])
    );
}

#[test]
fn picked_form_fields_follow_the_page_order_and_mix_with_own_entries() {
    let form =
        || {
            Schema::new()
                .component(TextInput::make("name").label("Name"))
                .component(TextInput::make("wait").label("Wait").suffix(" min"))
                .component(TextInput::make("token").label("Token").sensitive())
                .component(TextInput::make("group").label("Group").visible(
                    |ctx: &ClosureCtx<'_>| ctx.get("path").and_then(Value::as_str) == Some("relay"),
                ))
        };
    let record = |path: &str| json!({"name": "A", "wait": 5, "token": "s3", "group": "G", "path": path, "id": 9});
    let page = |path: &str| {
        Infolist::make(record(path))
            .form_fields(form(), ["wait", "group"])
            .entry(TextEntry::make("id").label("ID"))
            .form_fields(form(), ["token", "name"])
    };

    assert_eq!(
        pairs(&page("relay")),
        owned(&[
            ("Wait", "5 min"),
            ("Group", "G"),
            ("ID", "9"),
            ("Name", "A")
        ])
    );
    assert_eq!(
        pairs(&page("direct")),
        owned(&[("Wait", "5 min"), ("ID", "9"), ("Name", "A")])
    );
    // 默认记录投影按这份名单取值，敏感字段不能在里面。
    assert_eq!(page("relay").entry_names(), ["wait", "group", "id", "name"]);
}
