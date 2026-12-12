use super::{MarkdownButton, MarkdownEditor};

fn strip_kx_anchors(html: &str) -> String {
    let mut no_comments = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(pos) = rest.find("<!--") {
        no_comments.push_str(&rest[..pos]);
        let after = &rest[pos + 4..];
        if after.starts_with("kx:") || after.starts_with("/kx:") {
            if let Some(end) = after.find("-->") {
                rest = &after[end + 3..];
                continue;
            }
        }
        no_comments.push_str("<!--");
        rest = after;
    }
    no_comments.push_str(rest);
    let mut out = String::with_capacity(no_comments.len());
    let mut rest = no_comments.as_str();
    while let Some(pos) = rest.find(" data-kx-s=\"") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + " data-kx-s=\"".len()..];
        if let Some(end) = after.find('"') {
            let val = &after[..end];
            if !val.is_empty() && val.bytes().all(|b| b.is_ascii_digit() || b == b',') {
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push_str(" data-kx-s=\"");
        rest = after;
    }
    out.push_str(rest);
    out
}

/// 只保留 `.kxed-markdown-toolbar` 到它第一个 `</div>` 为止的片段，让工具栏断言不会被编辑器与预览里的内容干扰。
fn toolbar_of(html: &str) -> &str {
    let tail = html
        .split_once("kxed-markdown-toolbar")
        .expect("toolbar section")
        .1;
    tail.split_once("<textarea").expect("toolbar end").0
}

#[test]
fn renders_wrap_toolbar_editor_and_preview_in_contract_order() {
    let html = MarkdownEditor::make("body")
        .value("# Title")
        .render_to_string();
    let wrap = html.find("kxed-markdown-wrap").expect("wrap");
    let toolbar = html.find("kxed-markdown-toolbar").expect("toolbar");
    let editor = html.find("kxed-markdown-editor").expect("editor");
    let preview = html.find("kxed-markdown-preview").expect("preview");
    assert!(wrap < toolbar && toolbar < editor && editor < preview);
    assert!(html.contains("class=\"kxed-input kxed-markdown-editor\""));
    assert!(html.contains("<textarea"));
}

#[test]
fn preview_is_rendered_on_the_server_from_the_current_value() {
    let html = MarkdownEditor::make("body")
        .value("# Title\n\n- one")
        .render_to_string();
    assert!(html.contains("kxed-markdown-body"));
    assert!(html.contains("<h1>Title</h1>"));
    assert!(html.contains("<li>one</li>"));
}

#[test]
fn preview_container_stays_empty_for_a_blank_value() {
    let html = strip_kx_anchors(&MarkdownEditor::make("body").render_to_string());
    assert!(html.contains("<div class=\"kxed-markdown-preview\"></div>"));
}

#[test]
fn preview_drops_raw_html_and_script_urls_from_the_source() {
    let html = MarkdownEditor::make("body")
        .value("<script>alert(1)</script>\n\n[x](javascript:alert)")
        .render_to_string();
    let preview = html
        .split_once("kxed-markdown-preview")
        .expect("preview section")
        .1;
    assert!(!preview.contains("<script"));
    assert!(!preview.contains("javascript:"));
    assert!(!preview.contains("<a "));
    assert!(preview.contains("<p>x</p>"));
}

#[test]
fn editor_binds_live_so_the_server_rendered_preview_follows_typing() {
    let html = MarkdownEditor::make("body").render_to_string();
    assert!(html.contains("data-livecell-model=\"field:body\""));
    assert!(html.contains("data-livecell-events=\"input\""));
    assert!(html.contains("data-livecell-debounce=\"400\""));
}

#[test]
fn toolbar_buttons_call_the_runtime_markdown_component() {
    let html = MarkdownEditor::make("body").render_to_string();
    assert!(html.contains("x-ref=\"mdEditor\""));
    assert!(html.contains("x-data=\"kxedMarkdown()\""));
    assert!(html.contains(
        "x-on:click=\"insert($refs.mdEditor, &#39;**&#39;, &#39;**&#39;, &#39;wrap&#39;)\""
    ));
    assert!(html.contains("x-on:mousedown.prevent=\"\""));
    crate::sdui::csp_subset::assert_csp_subset(&html);
    let toolbar = toolbar_of(&html);
    assert!(!toolbar.contains(" title="), "{toolbar}");
    assert!(
        toolbar.contains("data-kxed-tooltip-text=\"Bold\""),
        "{toolbar}"
    );
    assert!(toolbar.contains("aria-label=\"Quote\""));
    assert!(toolbar.contains("><!--kx:t-->Numbered<!--/kx:t--></button>"), "{toolbar}");
    assert!(toolbar.contains("type=\"button\""));
}

#[test]
fn toolbar_and_preview_can_be_turned_off_independently() {
    let html = MarkdownEditor::make("body")
        .value("# Title")
        .without_toolbar()
        .without_preview()
        .render_to_string();
    assert!(!html.contains("kxed-markdown-toolbar"));
    assert!(!html.contains("kxed-markdown-preview"));
    assert!(!html.contains("<h1>Title</h1>"));
    assert!(html.contains("kxed-markdown-editor"));
}

#[test]
fn custom_toolbar_buttons_replace_the_default_set() {
    let html = MarkdownEditor::make("body")
        .toolbar_buttons([MarkdownButton::line("Task", "- [ ] ").title("Task item")])
        .render_to_string();
    let toolbar = toolbar_of(&html);
    assert!(toolbar.contains("aria-label=\"Task item\""));
    assert!(toolbar.contains("&#39;line&#39;"));
    assert!(!toolbar.contains("Bold"));
}

#[test]
fn appended_toolbar_button_keeps_the_default_set() {
    let html = MarkdownEditor::make("body")
        .toolbar_button(MarkdownButton::block("Note", ":::", ":::"))
        .render_to_string();
    let toolbar = toolbar_of(&html);
    assert!(
        toolbar.contains("data-kxed-tooltip-text=\"Bold\""),
        "{toolbar}"
    );
    assert!(toolbar.contains("aria-label=\"Note\""), "{toolbar}");
    assert!(
        !toolbar.contains("data-kxed-tooltip-text=\"Note\""),
        "a full-name label needs no tooltip"
    );
    assert!(toolbar.contains("&#39;block&#39;"));
}

#[test]
fn disabled_editor_locks_every_toolbar_button() {
    let editable = MarkdownEditor::make("body").render_to_string();
    let locked = MarkdownEditor::make("body")
        .disabled()
        .render_to_string();
    assert!(!toolbar_of(&editable).contains("disabled"));
    assert!(toolbar_of(&locked).contains("disabled"));
}

#[test]
fn readonly_editor_locks_the_toolbar_and_keeps_a_readonly_textarea() {
    let html = MarkdownEditor::make("body")
        .readonly()
        .render_to_string();
    assert!(toolbar_of(&html).contains("disabled"));
    let textarea = &html[html.find("<textarea").expect("textarea")..];
    let textarea = &textarea[..textarea.find('>').expect("textarea tag")];
    assert!(textarea.contains(" readonly"), "{textarea}");
    assert!(!textarea.contains(" disabled"), "{textarea}");
}

#[test]
fn rows_and_field_chrome_reach_the_rendered_control() {
    let html = MarkdownEditor::make("body")
        .label("Body")
        .helper_text("Markdown is supported")
        .rows(12_u16)
        .required()
        .render_to_string();
    assert!(html.contains("rows=\"12\""));
    assert!(html.contains("for=\"body\""));
    assert!(html.contains("Markdown is supported"));
    assert!(html.contains(" required"));
}
