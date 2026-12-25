//! 图标、图片与色块 entry：记录内容永远不能直接进 inline style 或 src。

use super::render;
use crate::sdui::PreEscaped;
use crate::sdui::infolist::{ColorEntry, IconEntry, ImageEntry};
use serde_json::json;

#[test]
fn icon_entries_only_colour_values_that_pass_the_allowlist() {
    let mapped = render(json!({"status": "active"}), |infolist| {
        infolist.entry(
            IconEntry::make("status")
                .icon("active", PreEscaped("on".to_string()))
                .color("active", "#0a0"),
        )
    });
    // 没有登记文字时图标旁写出取值本身，值行不会只剩一个图标。
    assert!(
        mapped.contains("<span class=\"kxed-infolist-icon\" style=\"color:#0a0\"><span aria-hidden=\"true\">on</span><span class=\"kxed-infolist-icon-label\">active</span></span>"),
        "{mapped}"
    );

    let injected = render(json!({"status": "active"}), |infolist| {
        infolist.entry(
            IconEntry::make("status")
                .icon("active", PreEscaped("on".to_string()))
                .color("active", "red;position:fixed"),
        )
    });
    assert!(!injected.contains("position:fixed"));
    assert!(!injected.contains("style="));

    let unmapped = render(json!({"status": "archived"}), |infolist| {
        infolist.entry(IconEntry::make("status").icon("active", PreEscaped("on".to_string())))
    });
    assert!(unmapped.contains(">archived</dd>"));
}

#[test]
fn icon_entries_write_the_state_text_next_to_the_icon() {
    let build = |value| {
        render(json!({"on_sale": value}), |infolist| {
            infolist.entry(
                IconEntry::make("on_sale")
                    .boolean(PreEscaped("on".to_string()), PreEscaped("off".to_string()))
                    .boolean_labels("Listed", "Unlisted"),
            )
        })
    };
    let listed = build(json!(true));
    assert!(
        listed.contains("<span aria-hidden=\"true\">on</span>"),
        "{listed}"
    );
    assert!(
        listed.contains("kxed-infolist-icon-label\">Listed</span>"),
        "{listed}"
    );
    assert!(!listed.contains("aria-label=\"true\""), "{listed}");
    assert!(build(json!(false)).contains("kxed-infolist-icon-label\">Unlisted</span>"));
}

#[test]
fn image_entries_reject_addresses_outside_the_scheme_allowlist() {
    let safe = render(json!({"avatar": "/media/a.png"}), |infolist| {
        infolist.entry(
            ImageEntry::make("avatar")
                .square(48)
                .circular()
                .alt("Avatar"),
        )
    });
    assert!(safe.contains(concat!(
        "<img class=\"kxed-infolist-image kxed-infolist-image-circle\" alt=\"Avatar\" height=\"48\" loading=\"lazy\" ",
        "src=\"/media/a.png\" width=\"48\">"
    )), "{safe}");
    let square = render(json!({"avatar": "/media/a.png"}), |infolist| {
        infolist.entry(ImageEntry::make("avatar").square(48))
    });
    assert!(!square.contains("kxed-infolist-image-circle"), "{square}");

    let blocked = render(json!({"avatar": "javascript:alert(1)"}), |infolist| {
        infolist.entry(ImageEntry::make("avatar").placeholder("no image"))
    });
    assert!(!blocked.contains("javascript:"));
    assert!(!blocked.contains("<img"));
    assert!(blocked.contains("<span class=\"kxed-infolist-placeholder\">no image</span>"));
}

#[test]
fn color_entries_render_a_swatch_only_for_allowlisted_colours() {
    let safe = render(json!({"brand": "#ff0000"}), |infolist| {
        infolist.entry(ColorEntry::make("brand"))
    });
    assert!(safe.contains(concat!(
        "<span class=\"kxed-infolist-color\" role=\"img\" aria-label=\"#ff0000\" ",
        "style=\"background:#ff0000\"></span> #ff0000"
    )));

    let named = render(json!({"brand": "rebeccapurple"}), |infolist| {
        infolist.entry(ColorEntry::make("brand"))
    });
    assert!(named.contains("style=\"background:rebeccapurple\""));

    for rejected in [
        "red;position:fixed",
        "#12345",
        "url(javascript:alert(1))",
        "var(--kxed-danger)",
    ] {
        let html = render(json!({ "brand": rejected }), |infolist| {
            infolist.entry(ColorEntry::make("brand"))
        });
        assert!(
            !html.contains("kxed-infolist-color"),
            "{rejected} produced a swatch"
        );
        assert!(!html.contains("style="), "{rejected} reached a style");
    }
}
