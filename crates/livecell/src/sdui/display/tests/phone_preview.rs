use super::attribute;
use crate::sdui::PhonePreview;

fn frame(html: &str) -> &str {
    let start = html.find("<iframe").expect("iframe");
    let end = start + html[start..].find('>').expect("tag end");
    &html[start..end]
}

#[test]
fn frame_is_named_locked_down_and_laid_out_at_the_logical_width() {
    let html = PhonePreview::make("样例页")
        .src("/preview/1")
        .render_to_string();
    let frame = frame(&html);
    assert_eq!(attribute(frame, "title"), Some("样例页"));
    assert_eq!(attribute(frame, "src"), Some("/preview/1"));
    assert_eq!(attribute(frame, "sandbox"), Some(""));
    assert_eq!(attribute(frame, "referrerpolicy"), Some("no-referrer"));
    assert_eq!(attribute(frame, "loading"), Some("lazy"));
    assert!(
        html.contains("--kxed-phone-width:390;--kxed-phone-height:844"),
        "{html}"
    );

    let wide = PhonePreview::make("样例页")
        .src("/preview/1")
        .width(780)
        .sandbox("allow-scripts")
        .render_to_string();
    assert_eq!(attribute(&wide, "sandbox"), Some("allow-scripts"));
    assert!(
        wide.contains("--kxed-phone-width:780;--kxed-phone-height:1688"),
        "{wide}"
    );
}

#[test]
fn srcdoc_is_escaped_and_replaces_an_earlier_address() {
    let html = PhonePreview::make("正文")
        .src("/preview/1")
        .srcdoc("<p title=\"a\">hi</p>")
        .render_to_string();
    let frame = frame(&html);
    assert_eq!(attribute(frame, "src"), None);
    assert_eq!(attribute(frame, "loading"), Some("lazy"));
    let document = attribute(frame, "srcdoc").expect("srcdoc");
    assert!(
        document.starts_with("&lt;p title=&quot;a&quot;"),
        "{document}"
    );
}

#[test]
fn missing_or_unsafe_sources_show_the_empty_state_instead_of_a_frame() {
    for preview in [
        PhonePreview::make("样例页"),
        PhonePreview::make("样例页").src("  "),
        PhonePreview::make("样例页").src("javascript:alert(1)"),
        PhonePreview::make("样例页").srcdoc(""),
    ] {
        let html = preview.render_to_string();
        assert!(!html.contains("<iframe"), "{html}");
        assert!(html.contains("kxed-empty"), "{html}");
    }
}

#[test]
fn empty_message_replaces_the_default_text() {
    let html = PhonePreview::make("样例页")
        .empty_message("保存后可预览")
        .render_to_string();
    assert!(html.contains("保存后可预览"), "{html}");
}

#[test]
fn frame_key_follows_the_document_so_unchanged_frames_stay_in_place() {
    let key = |preview: PhonePreview| {
        let html = preview.render_to_string();
        attribute(frame(&html), "data-livecell-key")
            .expect("frame key")
            .to_owned()
    };
    let draft = || PhonePreview::make("正文").srcdoc("<p>a</p>");
    assert_eq!(key(draft()), key(draft()));
    assert_ne!(
        key(draft()),
        key(PhonePreview::make("正文").srcdoc("<p>b</p>"))
    );
    assert_ne!(key(draft()), key(draft().sandbox("allow-scripts")));
}
