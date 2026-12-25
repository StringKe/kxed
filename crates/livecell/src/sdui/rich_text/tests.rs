use super::{RichTextDefaults, RichTextEdition, media_urls};
use crate::LivecellRuntime;
use crate::sdui::{ClosureCtx, Infolist, TextEntry};
use serde_json::{Value, json};
use std::time::Duration;

fn cloud(key: &str, version: &str) -> RichTextEdition {
    RichTextEdition::Cloud {
        key: key.to_string(),
        version: version.to_string(),
        timeout: Duration::from_secs(8),
        fallback: true,
    }
}

fn register(options: Value, edition: RichTextEdition) -> Result<(), String> {
    LivecellRuntime::default().set_rich_text_defaults(RichTextDefaults {
        options,
        edition,
        ..RichTextDefaults::default()
    })
}

#[test]
fn incomplete_or_mismatched_editions_are_refused_at_registration() {
    let pro = |license: &str| RichTextEdition::Pro {
        script: crate::script!(file: "assets/vendor/jodit.min.js"),
        style: crate::style!(file: "assets/vendor/jodit.min.css"),
        license: license.to_string(),
    };
    assert_eq!(register(Value::Null, RichTextEdition::Free), Ok(()));
    assert_eq!(register(json!({"height": 1}), pro("licence")), Ok(()));
    assert_eq!(register(Value::Null, cloud("key", "4.13.2")), Ok(()));

    let other_script = RichTextEdition::Pro {
        script: crate::script!(file: "assets/vendor/ace.min.js"),
        style: crate::style!(file: "assets/vendor/jodit.min.css"),
        license: "licence".to_string(),
    };
    for refused in [
        register(json!([]), RichTextEdition::Free),
        register(Value::Null, pro(" ")),
        register(Value::Null, other_script),
        register(Value::Null, cloud("", "4.13.2")),
        register(Value::Null, cloud("key", "")),
        register(Value::Null, cloud("key", "3.20.1")),
    ] {
        assert!(refused.is_err());
    }
}

#[test]
fn a_cloud_edition_carries_its_address_deadline_and_fallback() {
    let config = cloud("a&b", "4.13.2").config(&super::Settings::default());
    assert_eq!(
        config["script"],
        "https://cloud.xdsoft.net/v4/jodit-pro/?key=a%26b"
    );
    assert_eq!(config["timeoutMs"], 8000);
    let fallback = config["fallback"]["script"].as_str().unwrap();
    assert!(fallback.ends_with("/jodit.min.js"), "{fallback}");
}

#[test]
fn media_references_are_replaced_and_every_other_byte_is_kept() {
    let html = "<IMG src='media:a/1.png' srcset=\"media:a/1.png 1x, media:b_2.webp 2x\">\n\
        <p style=\"background:url(media:c.gif)\">social-media:x MEDIA:y media:</p>";
    assert_eq!(
        media_urls(html, "/m/{token}?v=1"),
        "<IMG src='/m/a/1.png?v=1' srcset=\"/m/a/1.png?v=1 1x, /m/b_2.webp?v=1 2x\">\n\
        <p style=\"background:url(/m/c.gif?v=1)\">social-media:x MEDIA:y media:</p>"
    );
    assert_eq!(media_urls(html, ""), html);
}

#[test]
fn the_detail_entry_hands_the_html_to_a_shadow_host_inside_a_frame() {
    let render = |record: Value| {
        Infolist::make(record)
            .entry(TextEntry::make("body").rich_text("p { margin: 0 }", "/media/{token}"))
            .render_to_string()
    };
    let html = render(json!({"body": "<script>1</script><img src=\"media:a.png\">"}));
    assert!(
        html.contains("<div class=\"kxed-rich-html-frame\"><kxed-rich-html"),
        "{html}"
    );
    assert!(html.contains("data-css=\"p { margin: 0 }\""), "{html}");
    assert!(
        html.contains(
            "data-html=\"&lt;script&gt;1&lt;/script&gt;&lt;img src=&quot;/media/a.png&quot;&gt;\""
        ),
        "{html}"
    );
    assert!(
        render(json!({})).contains("data-html=\"\""),
        "an empty body still renders the host"
    );
}

#[test]
fn the_detail_entry_declares_the_body_language_and_direction_only_when_set() {
    let render = |entry: TextEntry| {
        Infolist::make(json!({"body": "<p>x</p>", "locale": "ur"}))
            .entry(entry.rich_text("", ""))
            .render_to_string()
    };
    let plain = render(TextEntry::make("body"));
    assert!(plain.contains("<kxed-rich-html data-css"), "{plain}");

    let declared = render(
        TextEntry::make("body")
            .content_language(|ctx: &ClosureCtx<'_>| {
                ctx.get("locale")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            })
            .content_direction("rtl"),
    );
    assert!(
        declared.contains("<kxed-rich-html lang=\"ur\" dir=\"rtl\" data-css"),
        "{declared}"
    );
}
