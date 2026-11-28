//! 从 schema 派生的校验：渲染时看不见的页签、步骤与折叠面板里的字段同样在服务端执行。

use crate::sdui::layouts::{
    Collapse, CollapsePanel, Grid, Group, Section, Step, Tab, Tabs, Wizard,
};
use crate::sdui::schema::{Schema, Validator};
use crate::sdui::{Repeater, TextInput};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn keys(errors: &BTreeMap<String, Vec<String>>) -> Vec<&str> {
    errors.keys().map(String::as_str).collect()
}

fn required(name: &str) -> Schema {
    Schema::new().component(TextInput::make(name.to_string()).required())
}

fn form() -> Schema {
    Schema::new()
        .component(Section::make("Basics").schema([Grid::make(2u8).schema(required("title"))]))
        .component(Tabs::make("details").tabs([
            Tab::make("Main").schema(Schema::new().component(TextInput::make("summary"))),
            Tab::make("Extra").schema(required("tag")),
        ]))
        .component(Wizard::make("flow").steps([
            Step::make("One").schema(Schema::new().component(TextInput::make("first"))),
            Step::make("Two").schema(required("second")),
        ]))
        .component(
            Collapse::make("more")
                .panels([CollapsePanel::make("notes", "Notes").schema(required("note"))]),
        )
        .component(Group::make().visible(false).schema(required("hidden")))
        .component(Repeater::make("lines").schema(required("qty")))
}

fn filled() -> Value {
    json!({"title": "A", "tag": "t", "second": "s", "note": "n", "lines": []})
}

#[test]
fn required_fields_in_every_container_are_checked_even_when_not_on_screen() {
    let state = json!({"lines": [{"qty": "1"}, {"qty": ""}]});
    let errors = Validator::from_schema(form()).run(&state);
    assert_eq!(
        keys(&errors),
        ["lines.1.qty", "note", "second", "tag", "title"]
    );
}

#[test]
fn filled_values_pass_and_invisible_containers_are_skipped() {
    assert!(Validator::from_schema(form()).run(&filled()).is_empty());

    let hidden_repeater = Schema::new().component(
        Repeater::make("lines")
            .visible(false)
            .schema(required("qty")),
    );
    let errors = Validator::from_schema(hidden_repeater).run(&json!({"lines": [{"qty": ""}]}));
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn without_and_explicit_fields_adjust_the_derived_set() {
    let mut state = filled();
    state["title"] = json!("");
    state["extra"] = json!("");
    let errors = Validator::from_schema(form()).without("title").run(&state);
    assert!(errors.is_empty(), "{errors:?}");

    let errors = Validator::from_schema(form())
        .without("title")
        .field(&TextInput::make("extra").required())
        .run(&state);
    assert_eq!(keys(&errors), ["extra"]);

    let mut state = filled();
    state["tag"] = json!("");
    let relaxed = Validator::from_schema(form())
        .field(&TextInput::make("tag"))
        .run(&state);
    assert!(relaxed.is_empty(), "{relaxed:?}");

    let mut state = filled();
    state["lines"] = json!([{"qty": ""}]);
    let errors = Validator::from_schema(form()).without("lines").run(&state);
    assert!(errors.is_empty(), "{errors:?}");
}
