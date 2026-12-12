use crate::sdui::display::Code;

#[test]
fn inline_code_escapes_its_text() {
    let html = Code::inline("<script>").render_to_string();
    assert_eq!(
        html,
        "<code class=\"kxed-code\"><!--kx:t-->&lt;script&gt;<!--/kx:t--></code>"
    );
}

#[test]
fn code_block_carries_its_language_and_escapes_content() {
    let html = crate::sdui::strip_kx_anchors(
        &Code::block("<img src=x onerror=alert(1)>")
            .syntax("html")
            .render_to_string(),
    );
    assert!(
        html.starts_with("<div class=\"kxed-code-block\">"),
        "{html}"
    );
    assert!(html.contains("<pre class=\"kxed-code-pre\" data-language=\"html\">"));
    assert!(
        html.contains("<code>&lt;img src=x onerror=alert(1)&gt;</code>"),
        "{html}"
    );
    assert!(!html.contains("<img src=x onerror"));
    assert!(!html.contains("kxed-copy-button"));
}

#[test]
fn copyable_block_carries_the_raw_text_for_the_clipboard_and_skips_when_empty() {
    let html = Code::block("fn main() {}").copyable().render_to_string();
    assert!(html.contains("class=\"kxed-copy-button\""));
    assert!(html.contains("data-livecell-copy=\"fn main() {}\""));
    assert!(
        html.contains("<!--kx:t-->Copy<!--/kx:t--></button>"),
        "{html}"
    );

    let empty = Code::block("").copyable().render_to_string();
    assert!(!empty.contains("kxed-copy-button"));
}
