//! 对齐、行距与文字样式：每个工具只放开自己的取值，档位名在表外就拒绝。

use super::{doc, marked, media, page, parsed, rejected, text, Kind};
use crate::sdui::rich_text::{RichTextDoc, RichTextRules, RichTextTool as Tool};
use serde_json::{json, Value};

const ALIGN: &str = "content.0.attrs.textAlign";
const LINE_HEIGHT: &str = "content.0.attrs.lineHeight";
const STYLE: &str = "content.0.content.0.marks.0.attrs";

fn laid_out(attrs: Value) -> Value {
    doc(json!([{"type": "paragraph", "attrs": attrs, "content": [text("x")]}]))
}

fn styled(attrs: Value) -> Value {
    marked(json!([{"type": "textStyle", "attrs": attrs}]))
}

/// 除 `closed` 外全部放开。
fn without(closed: &[Tool]) -> RichTextRules {
    let open: Vec<Tool> = Tool::DEFAULT
        .iter()
        .copied()
        .filter(|tool| !closed.contains(tool))
        .collect();
    RichTextRules::new(&open)
}

#[test]
fn each_alignment_tool_opens_only_its_own_value() {
    let tools = [
        (Tool::AlignLeft, "left"),
        (Tool::AlignCenter, "center"),
        (Tool::AlignRight, "right"),
        (Tool::AlignJustify, "justify"),
    ];
    for (tool, name) in tools {
        let value = laid_out(json!({"textAlign": name}));
        RichTextDoc::parse(&value, &RichTextRules::new(&[tool]))
            .unwrap_or_else(|error| panic!("{tool:?} alone rejects {name}: {error}"));
        let closed = rejected(&value, &without(&[tool]));
        assert_eq!(closed, (Kind::InvalidAttribute, ALIGN.to_owned()), "{name}");
    }
    let none_open = without(&tools.map(|(tool, _)| tool));
    let found = rejected(&laid_out(json!({"textAlign": "left"})), &none_open);
    assert_eq!(found, (Kind::UnknownAttribute, ALIGN.to_owned()));

    let heading = json!({"type": "heading", "attrs": {"level": 2, "textAlign": "right", "lineHeight": "loose"}});
    parsed(&doc(json!([heading])));
}

#[test]
fn line_height_and_text_style_need_their_own_tool() {
    let cases = [
        (
            Tool::LineHeight,
            laid_out(json!({"lineHeight": "compact"})),
            LINE_HEIGHT.to_owned(),
        ),
        (
            Tool::TextColor,
            styled(json!({"color": "gray"})),
            format!("{STYLE}.color"),
        ),
        (
            Tool::Highlight,
            styled(json!({"background": "gray"})),
            format!("{STYLE}.background"),
        ),
        (
            Tool::FontSize,
            styled(json!({"size": "huge"})),
            format!("{STYLE}.size"),
        ),
    ];
    for (tool, value, path) in cases {
        RichTextDoc::parse(&value, &RichTextRules::new(&[tool]))
            .unwrap_or_else(|error| panic!("{tool:?} alone rejects its own value: {error}"));
        let found = rejected(&value, &without(&[tool]));
        assert_eq!(found, (Kind::UnknownAttribute, path), "{tool:?}");
    }
    let no_style = without(&[Tool::TextColor, Tool::Highlight, Tool::FontSize]);
    let found = rejected(&styled(json!({"color": "gray"})), &no_style);
    let mark = "content.0.content.0.marks.0".to_owned();
    assert_eq!(found, (Kind::UnknownMark, mark));
}

#[test]
fn values_outside_the_fixed_steps_are_rejected_in_place() {
    let cases = [
        (
            laid_out(json!({"textAlign": "start"})),
            Kind::InvalidAttribute,
            ALIGN.to_owned(),
        ),
        (
            laid_out(json!({"textAlign": null})),
            Kind::UnknownAttribute,
            ALIGN.to_owned(),
        ),
        (
            laid_out(json!({"lineHeight": 1.5})),
            Kind::InvalidAttribute,
            LINE_HEIGHT.to_owned(),
        ),
        (
            laid_out(json!({"lineHeight": "default"})),
            Kind::InvalidAttribute,
            LINE_HEIGHT.to_owned(),
        ),
        (
            styled(json!({"color": "#ff0000"})),
            Kind::InvalidAttribute,
            format!("{STYLE}.color"),
        ),
        (
            styled(json!({"background": "yellow"})),
            Kind::InvalidAttribute,
            format!("{STYLE}.background"),
        ),
        (
            styled(json!({"size": "14px"})),
            Kind::InvalidAttribute,
            format!("{STYLE}.size"),
        ),
        (
            styled(json!({"color": null})),
            Kind::UnknownAttribute,
            format!("{STYLE}.color"),
        ),
        (
            styled(json!({"fontFamily": "x"})),
            Kind::UnknownAttribute,
            format!("{STYLE}.fontFamily"),
        ),
        (styled(json!({})), Kind::MissingAttribute, STYLE.to_owned()),
        (
            marked(json!([{"type": "textStyle"}])),
            Kind::MissingAttribute,
            STYLE.to_owned(),
        ),
        (
            marked(json!([
                {"type": "textStyle", "attrs": {"color": "red"}},
                {"type": "textStyle", "attrs": {"size": "small"}},
            ])),
            Kind::InvalidContent,
            "content.0.content.0.marks.1".to_owned(),
        ),
    ];
    for (value, kind, path) in cases {
        let found = rejected(&value, &RichTextRules::all());
        assert_eq!(found, (kind, path), "{value}");
    }
}

#[test]
fn only_the_steps_in_use_reach_the_html() {
    let html = |value: &Value| parsed(value).to_html(&media, &page);
    assert_eq!(
        html(&laid_out(json!({"lineHeight": "compact"}))),
        "<p dir=\"auto\" data-kxed-line-height=\"compact\">x</p>"
    );
    assert_eq!(
        html(&styled(json!({"background": "purple"}))),
        "<p dir=\"auto\"><span data-kxed-text-background=\"purple\">x</span></p>"
    );
}
