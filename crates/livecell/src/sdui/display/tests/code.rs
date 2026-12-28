use crate::sdui::display::Code;

#[test]
fn inline_code_escapes_its_text() {
    let html = crate::sdui::strip_kx_anchors(&Code::inline("<script>").render_to_string());
    assert_eq!(html, "<code class=\"kxed-code\">&lt;script&gt;</code>");
}

#[test]
fn inline_code_carries_its_weight() {
    let html = crate::sdui::strip_kx_anchors(
        &Code::inline("app.example.com")
            .weight(crate::sdui::display::TextWeight::Bold)
            .render_to_string(),
    );
    assert_eq!(
        html,
        "<code class=\"kxed-code\" data-kxed-weight=\"bold\">app.example.com</code>"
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
    assert!(html.contains("<pre class=\"kxed-code-pre\" tabindex=\"0\" data-language=\"html\">"));
    assert!(
        html.contains("<code>&lt;img src=x onerror=alert(1)&gt;</code>"),
        "{html}"
    );
    assert!(!html.contains("<img src=x onerror"));
    assert!(!html.contains("data-kxed-copy-button"));
}

#[test]
fn copyable_block_carries_the_raw_text_for_the_clipboard_and_skips_when_empty() {
    let html = Code::block("fn main() {}").copyable().render_to_string();
    assert!(html.contains("data-kxed-copy-button"), "{html}");
    assert!(html.contains("data-livecell-copy=\"fn main() {}\""));
    assert!(html.contains("aria-label=\"Copy\""), "{html}");

    let empty = Code::block("").copyable().render_to_string();
    assert!(!empty.contains("data-kxed-copy-button"));
}

#[test]
fn copyable_block_forwards_locale_context_to_copy_button() {
    use crate::sdui::schema::ClosureCtx;
    use crate::sdui::{RenderCtx, SchemaComponentExt};

    let zh = crate::sdui::i18n::Locale::parse("zh-CN").unwrap();
    let page = RenderCtx::new("p", 0).with_locale(&zh, None);
    let ctx = ClosureCtx::empty().with_page_language(page);
    let html = Code::block("fn main() {}")
        .copyable()
        .render_schema_to_string(&ctx);
    assert!(html.contains("data-kxed-copy-done=\"已复制\""), "{html}");
}
