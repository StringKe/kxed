use super::{doc, linked, marked, paragraph, parsed, rejected, table, text, Kind};
use crate::sdui::rich_text::{RichTextDoc, RichTextRules, RichTextTool as Tool};
use serde_json::{json, Value};

const BLOCK: &str = "content.0";
const INLINE: &str = "content.0.content.0";
const MARK: &str = "content.0.content.0.marks.0";

/// 用全部工具解析，逐条核对拒绝的种类与位置。
#[track_caller]
fn assert_rejections(cases: Vec<(Value, Kind, String)>) {
    for (value, kind, path) in cases {
        let found = rejected(&value, &RichTextRules::all());
        assert_eq!(found, (kind, path), "{value}");
    }
}

fn case(value: Value, kind: Kind, path: &str) -> (Value, Kind, String) {
    (value, kind, path.to_owned())
}

fn block(node: Value) -> Value {
    doc(json!([node]))
}

fn item(first: Value) -> Value {
    json!({"type": "listItem", "content": [first]})
}

/// 文字节点落在第 `depth` 层的文档：`doc` 是第 1 层，中间全是引用。
fn nested(depth: usize) -> Value {
    let mut node = paragraph(json!([text("x")]));
    for _ in 3..depth {
        node = json!({"type": "blockquote", "content": [node]});
    }
    block(node)
}

#[test]
fn each_tool_opens_exactly_its_own_node_or_mark() {
    let line = item(paragraph(json!([text("x")])));
    let quote = json!({"type": "blockquote", "content": [paragraph(json!([]))]});
    let image = json!({"token": "a/b.png", "alt": "", "width": 1, "height": 65535});
    let cases = [
        (Tool::Bold, marked(json!([{"type": "bold"}]))),
        (Tool::Italic, marked(json!([{"type": "italic"}]))),
        (Tool::Underline, marked(json!([{"type": "underline"}]))),
        (Tool::Strike, marked(json!([{"type": "strike"}]))),
        (Tool::Link, linked(json!({"href": "https://e.test/"}))),
        (
            Tool::Heading2,
            block(json!({"type": "heading", "attrs": {"level": 2}})),
        ),
        (
            Tool::Heading3,
            block(json!({"type": "heading", "attrs": {"level": 3}})),
        ),
        (Tool::Quote, block(quote)),
        (
            Tool::Code,
            block(json!({"type": "codeBlock", "content": [text("x")]})),
        ),
        (
            Tool::BulletList,
            block(json!({"type": "bulletList", "content": [line]})),
        ),
        (
            Tool::NumberList,
            block(json!({"type": "orderedList", "attrs": {"start": 2}, "content": [line]})),
        ),
        (Tool::Image, block(json!({"type": "image", "attrs": image}))),
        (
            Tool::Table,
            block(table(json!([[paragraph(json!([text("x")]))]]))),
        ),
    ];
    for (tool, value) in cases {
        if let Err(error) = RichTextDoc::parse(&value, &RichTextRules::new(&[tool])) {
            panic!("{tool:?} alone rejects its own content: {error}");
        }
        let others: Vec<Tool> = Tool::DEFAULT
            .iter()
            .copied()
            .chain([Tool::Image])
            .filter(|other| *other != tool)
            .collect();
        let is_mark = matches!(
            tool,
            Tool::Bold | Tool::Italic | Tool::Underline | Tool::Strike | Tool::Link
        );
        let expected = if is_mark {
            (Kind::UnknownMark, MARK.to_owned())
        } else {
            (Kind::UnknownNode, BLOCK.to_owned())
        };
        assert_eq!(
            rejected(&value, &RichTextRules::new(&others)),
            expected,
            "{tool:?}"
        );
    }
}

#[test]
fn malformed_structure_reports_its_kind_and_path() {
    let quote = json!({"type": "blockquote", "content": [paragraph(json!([]))]});
    let bold_code = json!({"type": "text", "text": "x", "marks": [{"type": "bold"}]});
    let marked_break = json!({"type": "hardBreak", "marks": [{"type": "bold"}]});
    let repeated = json!([{"type": "bold"}, {"type": "italic"}, {"type": "bold"}]);
    assert_rejections(vec![
        case(json!("text"), Kind::InvalidContent, ""),
        case(json!({"content": []}), Kind::InvalidContent, ""),
        case(paragraph(json!([])), Kind::InvalidContent, ""),
        case(doc(json!({})), Kind::InvalidContent, "content"),
        case(
            block(json!({"type": "horizontalRule"})),
            Kind::UnknownNode,
            BLOCK,
        ),
        case(block(text("x")), Kind::InvalidContent, BLOCK),
        case(
            block(paragraph(json!([paragraph(json!([]))]))),
            Kind::InvalidContent,
            INLINE,
        ),
        case(
            block(json!({"type": "paragraph", "junk": 1})),
            Kind::UnknownAttribute,
            "content.0.junk",
        ),
        case(
            block(paragraph(json!([text("")]))),
            Kind::InvalidContent,
            "content.0.content.0.text",
        ),
        case(
            block(json!({"type": "blockquote"})),
            Kind::InvalidContent,
            "content.0.content",
        ),
        case(
            block(json!({"type": "codeBlock", "content": [{"type": "hardBreak"}]})),
            Kind::InvalidContent,
            INLINE,
        ),
        case(
            block(json!({"type": "codeBlock", "content": [bold_code]})),
            Kind::InvalidContent,
            "content.0.content.0.marks",
        ),
        case(
            block(json!({"type": "bulletList", "content": [item(quote)]})),
            Kind::InvalidContent,
            "content.0.content.0.content",
        ),
        case(
            block(paragraph(json!([marked_break]))),
            Kind::UnknownAttribute,
            "content.0.content.0.marks",
        ),
        case(
            marked(json!([{"type": "superscript"}])),
            Kind::UnknownMark,
            MARK,
        ),
        case(
            marked(repeated),
            Kind::InvalidContent,
            "content.0.content.0.marks.2",
        ),
        case(
            marked(Value::Null),
            Kind::UnknownAttribute,
            "content.0.content.0.marks",
        ),
    ]);
}

#[test]
fn attributes_outside_the_table_report_their_kind_and_path() {
    let heading = |attrs: Value| block(json!({"type": "heading", "attrs": attrs}));
    let list = |start: Value| {
        let line = item(paragraph(json!([])));
        block(json!({"type": "orderedList", "attrs": {"start": start}, "content": [line]}))
    };
    let level = "content.0.attrs.level";
    let start = "content.0.attrs.start";
    let indent = "content.0.attrs.indent";
    assert_rejections(vec![
        case(
            block(json!({"type": "heading"})),
            Kind::MissingAttribute,
            level,
        ),
        case(
            heading(json!({"level": "2"})),
            Kind::InvalidAttribute,
            level,
        ),
        case(heading(json!({"level": 1})), Kind::InvalidAttribute, level),
        case(heading(json!({"level": 4})), Kind::InvalidAttribute, level),
        case(
            heading(json!({"level": null})),
            Kind::UnknownAttribute,
            level,
        ),
        case(
            heading(json!({"level": 2, "indent": 1})),
            Kind::UnknownAttribute,
            indent,
        ),
        case(list(json!(0)), Kind::InvalidAttribute, start),
        case(list(json!(100_000)), Kind::InvalidAttribute, start),
        case(list(Value::Null), Kind::UnknownAttribute, start),
        case(
            block(json!({"type": "paragraph", "attrs": {"indent": 1}})),
            Kind::UnknownAttribute,
            indent,
        ),
    ]);
}

#[test]
fn links_carry_exactly_one_of_an_allowed_href_or_a_target() {
    let attrs = format!("{MARK}.attrs");
    let href = format!("{MARK}.attrs.href");
    let target = format!("{MARK}.attrs.target");
    let site = "https://e.test/";
    let mut cases = vec![
        case(linked(json!({})), Kind::MissingAttribute, &attrs),
        case(
            linked(json!({"href": site, "target": "page:1"})),
            Kind::InvalidAttribute,
            &attrs,
        ),
        case(
            linked(json!({"href": site, "target": null})),
            Kind::UnknownAttribute,
            &target,
        ),
        case(
            linked(json!({"href": site, "rel": "x"})),
            Kind::UnknownAttribute,
            &format!("{MARK}.attrs.rel"),
        ),
        case(
            linked(json!({"target": ""})),
            Kind::InvalidAttribute,
            &target,
        ),
    ];
    for refused in [
        "javascript:alert(1)",
        "/relative",
        "//e.test/x",
        "https://e.test/a b",
        "http:e.test",
        "https://",
        "ftp://e.test/",
    ] {
        let value = linked(json!({"href": refused}));
        cases.push(case(value, Kind::InvalidAttribute, &href));
    }
    assert_rejections(cases);

    for accepted in ["https://e.test/x?y=1#z", "HTTP://e.test", "mailto:a@e.test"] {
        parsed(&linked(json!({"href": accepted})));
    }
    let phone_only = RichTextRules::all().link_protocols(&["tel"]);
    RichTextDoc::parse(&linked(json!({"href": "TEL:+15550100"})), &phone_only)
        .expect("a listed protocol is accepted");
    let found = rejected(&linked(json!({"href": site})), &phone_only);
    assert_eq!(found, (Kind::InvalidAttribute, href));
}

#[test]
fn images_carry_exactly_a_safe_token_alt_and_whole_number_sides() {
    let with = |key: &str, value: Value| {
        let mut attrs = json!({"token": "a/b.png", "alt": "", "width": 10, "height": 10});
        attrs[key] = value;
        block(json!({"type": "image", "attrs": attrs}))
    };
    let unsized_image = json!({"token": "a/b.png", "width": 10, "height": 10});
    let token = "content.0.attrs.token";
    let width = "content.0.attrs.width";
    let alt = "content.0.attrs.alt";
    assert_rejections(vec![
        case(
            with("token", json!("../secret")),
            Kind::InvalidAttribute,
            token,
        ),
        case(
            with("token", json!("https://e.test/x.png")),
            Kind::InvalidAttribute,
            token,
        ),
        case(
            with("token", json!("a\\b.png")),
            Kind::InvalidAttribute,
            token,
        ),
        case(with("width", json!(0)), Kind::InvalidAttribute, width),
        case(with("width", json!(1.5)), Kind::InvalidAttribute, width),
        case(with("width", json!(65_536)), Kind::InvalidAttribute, width),
        case(
            with("alt", json!("x".repeat(513))),
            Kind::InvalidAttribute,
            alt,
        ),
        case(
            with("src", json!("https://e.test/x.png")),
            Kind::UnknownAttribute,
            "content.0.attrs.src",
        ),
        case(
            block(json!({"type": "image", "attrs": unsized_image})),
            Kind::MissingAttribute,
            alt,
        ),
    ]);
    parsed(&with("alt", json!("x".repeat(512))));
}

#[test]
fn nesting_and_size_stop_at_the_parser_limits() {
    let all = RichTextRules::all();
    parsed(&nested(RichTextRules::MAX_DEPTH));
    let too_deep = rejected(&nested(RichTextRules::MAX_DEPTH + 1), &all);
    let deepest = [BLOCK; RichTextRules::MAX_DEPTH].join(".");
    assert_eq!(too_deep, (Kind::TooDeep, deepest));

    let sized = |bytes: usize| block(paragraph(json!([text(&"a".repeat(bytes))])));
    let envelope = serde_json::to_vec(&sized(0))
        .expect("a value serializes")
        .len();
    parsed(&sized(RichTextRules::MAX_BYTES - envelope));
    let too_large = rejected(&sized(RichTextRules::MAX_BYTES - envelope + 1), &all);
    assert_eq!(too_large, (Kind::TooLarge, String::new()));
}
