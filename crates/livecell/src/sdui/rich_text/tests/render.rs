use super::{doc, media, page, paragraph, parsed, picture, text};
use crate::sdui::rich_text::RichTextRules;
use serde_json::{json, Value};

const SAMPLE: &str = include_str!("../fixtures/all_tools.json");
const REL: &str = "rel=\"noopener noreferrer nofollow\"";
const LAZY: &str = "loading=\"lazy\" decoding=\"async\"";

fn unresolved(_: &str) -> Option<String> {
    None
}

fn target_link(target: &str) -> Value {
    let link = json!({"type": "link", "attrs": {"target": target}});
    json!({"type": "text", "text": "go", "marks": [link]})
}

#[test]
fn the_shared_sample_parses_reads_back_and_renders() {
    let sample = parsed(&serde_json::from_str(SAMPLE).expect("the sample is JSON"));
    assert!(!sample.is_blank());
    assert_eq!(sample.image_tokens(), ["uploads/2026/cover.png"]);
    assert_eq!(sample.link_targets(), ["page:42"]);
    let plain = "Launch notes\nPlain, bold, italic, struck\nsite and page\nDetails\nQuoted line\n\
                 let total = 1 < 2;\nprint(total)\nFirst\nSecond\nNested\nOnly\nCover\n结尾段落";
    assert_eq!(sample.plain_text(), plain);
    // 代码块里的那个换行是文字，其余换行与图片的 alt 不计入字数。
    let separators = plain.matches('\n').count() - 1;
    let counted = plain.chars().count() - separators - "Cover".len();
    assert_eq!(sample.char_count(), counted);
    let html = [
        "<h2 dir=\"auto\">Launch notes</h2>".to_owned(),
        "<p dir=\"auto\">Plain, <strong>bold</strong>, <em>italic</em>, <s>struck</s><br>".into(),
        format!("<a href=\"https://example.com/a?b=1&amp;c=2\" {REL}>site</a> and "),
        format!("<a href=\"/go/page:42\" {REL}>page</a></p>"),
        "<h3 dir=\"auto\">Details</h3>".into(),
        // 只有最外层的块带 dir：里层再写，外层的 auto 就算不出方向。
        "<blockquote dir=\"auto\"><p>Quoted line</p></blockquote>".into(),
        "<pre dir=\"ltr\"><code>let total = 1 &lt; 2;\nprint(total)</code></pre>".into(),
        "<ul dir=\"auto\"><li><p>First</p></li>".into(),
        "<li><p>Second</p>".into(),
        "<ol start=\"3\"><li><p>Nested</p></li></ol>".into(),
        "</li></ul>".into(),
        "<ol dir=\"auto\"><li><p>Only</p></li></ol>".into(),
        "<img src=\"/media/uploads/2026/cover.png\" alt=\"Cover\" width=\"1200\" height=\"630\" "
            .into(),
        format!("{LAZY}><p dir=\"auto\">结尾段落</p>"),
    ];
    assert_eq!(sample.to_html(&media, &page), html.concat());
}

#[test]
fn blank_documents_have_no_image_and_only_whitespace() {
    let blank = [
        Value::Null,
        doc(json!([])),
        doc(json!([paragraph(json!([]))])),
        doc(json!([paragraph(json!([text(" \t\n\u{a0}\u{3000}")]))])),
        doc(json!([paragraph(json!([{"type": "hardBreak"}]))])),
        doc(json!([paragraph(json!([text("\u{feff}")]))])),
        doc(json!([{"type": "codeBlock"}])),
    ];
    for value in &blank {
        assert!(parsed(value).is_blank(), "{value}");
    }
    let empty = parsed(&Value::Null);
    assert_eq!((empty.plain_text(), empty.char_count()), (String::new(), 0));
    assert_eq!(empty.to_html(&media, &page), "");

    let filled = [
        doc(json!([paragraph(json!([text(" x ")]))])),
        doc(json!([picture("a/b.png", "")])),
    ];
    for value in &filled {
        assert!(!parsed(value).is_blank(), "{value}");
    }
}

#[test]
fn reading_keeps_document_order_and_repeats() {
    let links = json!([
        target_link("page:2"),
        {"type": "hardBreak"},
        target_link("page:1"),
        target_link("page:2"),
    ]);
    let read = parsed(&doc(json!([
        paragraph(json!([])),
        picture("b.png", ""),
        paragraph(links),
        picture("a.png", "Alt"),
        picture("b.png", ""),
    ])));
    assert_eq!(read.image_tokens(), ["b.png", "a.png", "b.png"]);
    assert_eq!(read.link_targets(), ["page:2", "page:1", "page:2"]);
    assert_eq!(read.plain_text(), "\ngo\ngogo\nAlt");
    assert_eq!(read.char_count(), 6);
}

#[test]
fn html_escapes_text_and_attributes_and_nests_marks_in_a_fixed_order() {
    let link = json!({"type": "link", "attrs": {"href": "https://e.test/?a=\"1\"&b='2'"}});
    let marks = json!([{"type": "strike"}, link, {"type": "italic"}, {"type": "bold"}]);
    let read = parsed(&doc(json!([
        paragraph(json!([{"type": "text", "text": "<b> & \"q\"", "marks": marks}])),
        picture("a/b.png", "a \"b\" <c>"),
    ])));
    let html = [
        "<p dir=\"auto\">".to_owned(),
        format!("<a href=\"https://e.test/?a=&quot;1&quot;&amp;b=&#39;2&#39;\" {REL}>"),
        "<strong><em><s>&lt;b&gt; &amp; \"q\"</s></em></strong></a></p>".into(),
        "<img src=\"/media/a/b.png\" alt=\"a &quot;b&quot; &lt;c&gt;\" ".into(),
        format!("width=\"2\" height=\"3\" {LAZY}>"),
    ];
    assert_eq!(read.to_html(&media, &page), html.concat());
}

#[test]
fn html_drops_images_and_unwraps_links_without_a_safe_address() {
    let read = parsed(&doc(json!([
        paragraph(json!([target_link("page:1")])),
        picture("a/b.png", "Alt"),
    ])));
    let script = |_: &str| Some("javascript:alert(1)".to_owned());
    for html in [
        read.to_html(&unresolved, &unresolved),
        read.to_html(&script, &script),
    ] {
        assert_eq!(html, "<p dir=\"auto\">go</p>");
    }
    assert!(!read.to_html(&media, &page).contains("target="));
}

#[test]
fn a_text_entry_shows_a_valid_document_and_the_placeholder_otherwise() {
    use crate::sdui::{Infolist, TextEntry};
    let entry = |name: &str| {
        TextEntry::make(name)
            .placeholder("unset")
            .rich_text(RichTextRules::all(), media, page)
    };
    let record = json!({
        "body": doc(json!([paragraph(json!([text("hi")]))])),
        "broken": {"type": "table"},
        "blank": doc(json!([paragraph(json!([]))])),
    });
    let html = Infolist::make(record)
        .entry(entry("body"))
        .entry(entry("broken"))
        .entry(entry("blank"))
        .entry(entry("missing"))
        .render_to_string();
    let html = crate::sdui::strip_kx_anchors(&html);
    let body = "class=\"kxed-rich-text-body\"";
    assert_eq!(html.matches(body).count(), 1, "{html}");
    assert!(html.contains("<p dir=\"auto\">hi</p>"), "{html}");
    let placeholder = "<span class=\"kxed-infolist-placeholder\">unset</span>";
    assert_eq!(html.matches(placeholder).count(), 3, "{html}");
}
