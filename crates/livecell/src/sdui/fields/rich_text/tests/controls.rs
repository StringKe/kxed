//! 工具栏里的下拉与表格面板：列出哪些项、默认项怎么表示、锁定与禁用条件。

use super::{attribute, json_attribute, render, tool_buttons, tools};
use crate::sdui::fields::rich_text::{RichText, RichTextTool};
use serde_json::json;

fn with(tools: &[RichTextTool]) -> String {
    render(RichText::make("body").toolbar(tools), json!({}))
}

/// 下拉选项的 `工具:取值` 与名称，按渲染顺序。
fn options(html: &str) -> Vec<(String, String)> {
    html.split("<button")
        .skip(1)
        .filter_map(|button| {
            let wire = attribute(button, "data-kxed-richtext-option")?;
            let (_, label) = button.split_once("class=\"kxed-menu-label\">")?;
            let (_, label) = label.split_once("<!--kx:t-->")?;
            let (label, _) = label.split_once("<!--/kx:t-->")?;
            Some((wire, label.to_owned()))
        })
        .collect()
}

fn wires(html: &str) -> Vec<String> {
    options(html).into_iter().map(|(wire, _)| wire).collect()
}

#[test]
fn heading_levels_share_one_dropdown_that_lists_only_the_open_ones() {
    let both = with(&[
        RichTextTool::Bold,
        RichTextTool::Heading3,
        RichTextTool::Undo,
        RichTextTool::Heading2,
    ]);
    assert_eq!(tools(&both), ["bold", "block", "undo"]);
    assert_eq!(
        wires(&both),
        ["block:", "block:heading2", "block:heading3"],
        "{both}"
    );
    // 编辑器拿到的仍是声明的工具，下拉只是它们的呈现。
    let config = json_attribute(&both, "data-kxed-richtext");
    assert_eq!(
        config["tools"],
        json!(["bold", "heading3", "undo", "heading2"])
    );

    let one = with(&[RichTextTool::Heading3]);
    assert_eq!(wires(&one), ["block:", "block:heading3"]);
    assert!(one.contains("x-bind:disabled=\"off.heading3\""), "{one}");
    assert!(wires(&with(&[RichTextTool::Bold])).is_empty());
}

#[test]
fn preset_dropdowns_start_with_the_default_and_name_every_step() {
    let labels = |tool| -> Vec<(String, String)> { options(&with(&[tool])) };
    let pairs = |slug: &str, expected: &[(&str, &str)]| -> Vec<(String, String)> {
        expected
            .iter()
            .map(|(value, label)| (format!("{slug}:{value}"), (*label).to_owned()))
            .collect()
    };
    let colors = [
        ("", "Default"),
        ("gray", "Gray"),
        ("red", "Red"),
        ("orange", "Orange"),
        ("green", "Green"),
        ("blue", "Blue"),
        ("purple", "Purple"),
    ];
    let sample = with(&[RichTextTool::TextColor]);
    assert_eq!(options(&sample), pairs("textColor", &colors), "{sample}");
    assert_eq!(labels(RichTextTool::Highlight), pairs("highlight", &colors));
    assert_eq!(
        wires(&with(&[RichTextTool::FontSize])),
        [
            "fontSize:",
            "fontSize:small",
            "fontSize:large",
            "fontSize:huge"
        ]
    );
    assert_eq!(
        wires(&with(&[RichTextTool::LineHeight])),
        [
            "lineHeight:",
            "lineHeight:compact",
            "lineHeight:relaxed",
            "lineHeight:loose"
        ]
    );

    let html = with(&[RichTextTool::TextColor]);
    let trigger = tool_buttons(&html)[0];
    assert_eq!(
        attribute(trigger, "aria-label").as_deref(),
        Some("Text color")
    );
    let panel = attribute(trigger, "aria-controls").expect("the trigger names its panel");
    assert!(html.contains(&format!("id=\"{panel}\"")), "{html}");
}

#[test]
fn a_locked_field_disables_the_dropdown_triggers() {
    let field = RichText::make("body")
        .toolbar(&[RichTextTool::Heading2, RichTextTool::FontSize])
        .readonly();
    let html = render(field, json!({}));
    let triggers = tool_buttons(&html);
    assert_eq!(triggers.len(), 2);
    assert!(
        triggers.iter().all(|tag| tag.contains(" disabled")),
        "{triggers:?}"
    );
}

#[test]
fn the_table_panel_comes_with_the_table_tool() {
    let html = with(&[RichTextTool::Table]);
    let (_, panel) = html
        .split_once("aria-label=\"Table actions\"")
        .expect("the table panel");
    for (action, off) in [
        ("rowAbove", Some("addRow")),
        ("rowBelow", Some("addRow")),
        ("deleteRow", Some("deleteRow")),
        ("columnLeft", Some("addColumn")),
        ("columnRight", Some("addColumn")),
        ("deleteColumn", Some("deleteColumn")),
        ("toggleHeader", None),
        ("deleteTable", None),
    ] {
        let call = format!("editTable('{action}')");
        let button = panel
            .split("<button")
            .skip(1)
            .map(|rest| rest.split('>').next().unwrap_or(rest))
            .find(|tag| attribute(tag, "x-on:click").as_deref() == Some(&call))
            .unwrap_or_else(|| panic!("{action}: {panel}"));
        let bound = attribute(button, "x-bind:disabled");
        assert_eq!(bound, off.map(|off| format!("tableOff.{off}")), "{action}");
    }
    let plain = with(&[RichTextTool::Bold]);
    assert!(!plain.contains("editTable("), "{plain}");
}
