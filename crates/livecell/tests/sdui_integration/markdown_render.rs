//! `markdown_to_html` 与 `markdown_body` 的公开合同：开启的四个扩展各自产出什么标签、关着的扩展不改写源文本、原始 HTML 与危险 URL 在哪一步被丢掉，以及代码内容的转义。断言只看返回的 HTML 字符串。

use kxed_livecell::sdui::{
    AssetCollector, HtmlBuffer, RenderSink, RenderSsr, ViewAsset, markdown_body, markdown_to_html,
};

#[test]
fn tables_keep_the_alignment_declared_in_the_delimiter_row() {
    let html = markdown_to_html("| a | b |\n| :- | -: |\n| 1 | 2 |");
    assert!(html.contains("<table>"), "{html}");
    assert!(
        html.contains("<th style=\"text-align: left\">a</th>"),
        "{html}"
    );
    assert!(
        html.contains("<th style=\"text-align: right\">b</th>"),
        "{html}"
    );
    assert!(
        html.contains("<td style=\"text-align: right\">2</td>"),
        "{html}"
    );
}

#[test]
fn task_list_items_render_as_disabled_checkboxes() {
    let html = markdown_to_html("- [ ] todo\n- [x] done");
    assert!(
        html.contains("<input disabled=\"\" type=\"checkbox\"/>"),
        "{html}"
    );
    assert!(
        html.contains("<input disabled=\"\" type=\"checkbox\" checked=\"\"/>"),
        "{html}"
    );
}

#[test]
fn strikethrough_and_footnotes_reach_their_own_tags() {
    let struck = markdown_to_html("~~gone~~");
    assert!(struck.contains("<del>gone</del>"), "{struck}");

    let noted = markdown_to_html("text[^a]\n\n[^a]: note");
    assert!(
        noted.contains("<sup class=\"footnote-reference\"><a href=\"#kxed-fn-61\">1</a></sup>"),
        "{noted}"
    );
    assert!(
        noted.contains("<div class=\"footnote-definition\" id=\"kxed-fn-61\">"),
        "{noted}"
    );
}

#[test]
fn footnote_labels_cannot_claim_an_application_id() {
    let html = markdown_to_html("see[^Feed] and[^b]\n\n[^feed]: user text\n\n[^b]: other");
    assert!(!html.contains("id=\"feed\""), "{html}");
    assert!(!html.contains("id=\"Feed\""), "{html}");
    assert!(
        html.contains("<a href=\"#kxed-fn-66656564\">1</a>"),
        "{html}"
    );
    assert!(
        html.contains("<div class=\"footnote-definition\" id=\"kxed-fn-66656564\">"),
        "{html}"
    );
    assert!(html.contains("<a href=\"#kxed-fn-62\">2</a>"), "{html}");
}

#[test]
fn extensions_that_stay_off_leave_the_source_text_alone() {
    // heading attributes 关着：`{#slug}` 是正文，源文本决定不了主题槽位的 id。
    let heading = markdown_to_html("# Title {#slug}");
    assert!(heading.contains("<h1>Title {#slug}</h1>"), "{heading}");
    assert!(!heading.contains("id=\"slug\""), "{heading}");

    // smart punctuation 关着：引号与连字符保持作者写的形状。
    let quotes = markdown_to_html("\"quoted\" -- dash");
    assert!(quotes.contains("<p>\"quoted\" -- dash</p>"), "{quotes}");
}

#[test]
fn raw_html_is_dropped_inside_block_inline_and_table_positions() {
    let block = markdown_to_html("<script>alert(1)</script>\n\n**bold**");
    assert!(!block.contains("<script"), "{block}");
    assert!(!block.contains("alert(1)"), "{block}");
    assert!(block.contains("<strong>bold</strong>"), "{block}");

    let inline = markdown_to_html("before <img src=x onerror=alert(1)> after");
    assert!(!inline.contains("onerror"), "{inline}");
    assert!(inline.contains("before"), "{inline}");
    assert!(inline.contains("after"), "{inline}");

    let cell = markdown_to_html("| a |\n| - |\n| <img src=x onerror=alert(1)> |");
    assert!(cell.contains("<table>"), "{cell}");
    assert!(!cell.contains("onerror"), "{cell}");
    assert!(!cell.contains("<img"), "{cell}");
}

#[test]
fn raw_html_spanning_blank_lines_and_several_events_is_dropped_whole() {
    let script = markdown_to_html("<script>\n\nalert(1)\n\n</script>\n\nafter");
    assert!(!script.contains("<script"), "{script}");
    assert!(!script.contains("alert(1)"), "{script}");
    assert!(script.contains("<p>after</p>"), "{script}");

    let comment = markdown_to_html("<!--\n\n<img src=x onerror=alert(1)>\n\n-->\n\ntail");
    assert!(!comment.contains("onerror"), "{comment}");
    assert!(!comment.contains("<!--"), "{comment}");
    assert!(comment.contains("<p>tail</p>"), "{comment}");

    let block = markdown_to_html("<div onclick=\"alert(1)\">\n<svg onload=alert(2)>\n</div>");
    assert!(!block.contains("onclick"), "{block}");
    assert!(!block.contains("onload"), "{block}");

    let anchor = markdown_to_html(
        "x <a href=\"javascript:alert(1)\">label</a> <span\nonmouseover=alert(2)>y</span>",
    );
    assert!(!anchor.contains("javascript:"), "{anchor}");
    assert!(!anchor.contains("<a "), "{anchor}");
    assert!(!anchor.contains("onmouseover"), "{anchor}");
    assert!(anchor.contains("label"), "{anchor}");
    assert!(anchor.contains('y'), "{anchor}");
}

#[test]
fn nested_links_and_images_keep_each_verdict_paired_with_its_end_tag() {
    let html = markdown_to_html(
        "[![a](/ok.png)](javascript:x) [![b](data:x)](/fine) [ok](https://e.test)",
    );
    assert!(!html.contains("javascript:"), "{html}");
    assert!(!html.contains("data:x"), "{html}");
    assert!(html.contains("<img src=\"/ok.png\" alt=\"a\" />"), "{html}");
    assert!(html.contains("<a href=\"/fine\">b</a>"), "{html}");
    assert!(html.contains("<a href=\"https://e.test\">ok</a>"), "{html}");
    assert_eq!(
        html.matches("<a ").count(),
        html.matches("</a>").count(),
        "{html}"
    );
}

#[test]
fn only_the_allowed_schemes_survive_the_link_filter() {
    let html = markdown_to_html(
        "[blocked](JAVASCRIPT:alert) [b](/docs/a.md) [c](mailto:x@y.z) [d](https://e.test/a?b=1&c=2)",
    );
    assert!(!html.contains("JAVASCRIPT"), "{html}");
    assert!(html.contains("<a href=\"/docs/a.md\">b</a>"), "{html}");
    assert!(html.contains("<a href=\"mailto:x@y.z\">c</a>"), "{html}");
    assert!(
        html.contains("<a href=\"https://e.test/a?b=1&amp;c=2\">d</a>"),
        "{html}"
    );
    // 被拒的那条只丢标签，链接文字仍按普通行内内容渲染。
    assert_eq!(html.matches("<a href=").count(), 3, "{html}");
    assert!(html.contains("blocked"), "{html}");
}

#[test]
fn images_follow_the_same_scheme_policy_as_links() {
    let kept = markdown_to_html("![logo](/a.png)");
    assert!(
        kept.contains("<img src=\"/a.png\" alt=\"logo\" />"),
        "{kept}"
    );

    let dropped = markdown_to_html("![caption](data:text/html;base64,PHN2Zz4=)");
    assert!(!dropped.contains("<img"), "{dropped}");
    assert!(!dropped.contains("data:text/html"), "{dropped}");
    // 图片标签被丢掉之后 alt 的事件仍按普通行内内容渲染，图片退化成文字而不是消失。
    assert!(dropped.contains("caption"), "{dropped}");
}

#[test]
fn code_keeps_its_content_as_text_in_both_block_and_span_form() {
    let block = markdown_to_html("```rust\nlet tag = \"<b>\";\n```");
    assert!(
        block.contains("<pre tabindex=\"0\"><code class=\"language-rust\">"),
        "{block}"
    );
    assert!(block.contains("\"&lt;b&gt;\""), "{block}");
    assert!(!block.contains("<b>"), "{block}");

    let span = markdown_to_html("inline `<b>` code");
    assert!(span.contains("<code>&lt;b&gt;</code>"), "{span}");
}

#[test]
fn the_read_only_body_wraps_rendered_markdown_and_carries_its_stylesheet() {
    let body = markdown_body("# Title");
    let mut buf = HtmlBuffer::new();
    let mut collector = AssetCollector::new();
    let mut sink = RenderSink::new(&mut buf, &mut collector);
    body.render_to(&mut sink);
    let rendered = buf.into_string();
    let assets = collector.finish();

    assert!(
        rendered.starts_with("<div class=\"kxed-markdown-body\"") && rendered.ends_with("</div>"),
        "{rendered}"
    );
    assert!(rendered.contains("<h1>Title</h1>"), "{rendered}");
    let hrefs: Vec<&str> = assets
        .items()
        .iter()
        .filter_map(|asset| match asset {
            ViewAsset::StyleSheet { href, .. } => Some(href.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        hrefs.iter().any(|href| href.ends_with("markdown.css")),
        "{hrefs:?}"
    );

    // 空源不进 DOM，外层的 `:empty` 规则因此仍然成立。
    let mut empty_buf = HtmlBuffer::new();
    let mut empty_collector = AssetCollector::new();
    let mut empty_sink = RenderSink::new(&mut empty_buf, &mut empty_collector);
    markdown_body("   ").render_to(&mut empty_sink);
    assert!(empty_buf.into_string().is_empty());
}
