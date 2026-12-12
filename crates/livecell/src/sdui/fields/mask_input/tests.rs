use super::pattern::Mask;
use super::MaskInput;
use crate::sdui::schema::{ClosureCtx, Dehydrator, Validator};
use crate::sdui::{RenderOperation, SchemaComponentExt, Viewer};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const PHONE: &str = "(999) 999-9999";

fn render_with(field: &MaskInput, state: Value, restore: bool) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, restore);
    field.render_schema_to_string(&ctx)
}

fn input<'a>(html: &'a str, marker: &str) -> &'a str {
    html.split("<input")
        .skip(1)
        .map(|tag| tag.split('>').next().unwrap_or(tag))
        .find(|tag| tag.contains(marker))
        .unwrap_or_else(|| panic!("no input with {marker}: {html}"))
}

fn errors(field: &MaskInput, state: Value) -> Vec<String> {
    Validator::new()
        .field(field)
        .run(&state)
        .remove("phone")
        .unwrap_or_default()
}

#[test]
fn the_mask_parses_formats_lazily_and_accepts_only_complete_values() {
    let mask = Mask::parse(PHONE);
    assert_eq!(mask.width(), 14);
    assert!(mask.numeric());
    assert_eq!(mask.placeholder('_'), "(___) ___-____");
    assert_eq!(mask.format(""), "");
    assert_eq!(mask.format("555"), "(555");
    assert_eq!(mask.format("5551"), "(555) 1");
    assert_eq!(mask.format("5551234567"), "(555) 123-4567");
    assert_eq!(mask.raw("(555) 123-4567").as_deref(), Some("5551234567"));
    assert_eq!(mask.raw("5551234567").as_deref(), Some("5551234567"));
    for invalid in [
        "555123",
        "(555) 123-456a",
        "555-123-4567",
        "(555)-123-4567",
        "55512345678",
    ] {
        assert_eq!(mask.raw(invalid), None, "{invalid}");
    }

    let mixed = Mask::parse("aa-*9");
    assert!(!mixed.numeric());
    assert_eq!(mixed.raw("AB-#1").as_deref(), Some("AB#1"));
    assert_eq!(mixed.raw("A1-#1"), None);
    assert_eq!(mixed.format("AB#1"), "AB-#1");

    let escaped = Mask::parse("+\\9 999%");
    assert_eq!(escaped.placeholder('_'), "+9 ___%");
    assert_eq!(escaped.format("123"), "+9 123%");
    assert_eq!(escaped.raw("123").as_deref(), Some("123"));
    assert_eq!(escaped.raw("+9 123%").as_deref(), Some("123"));
}

#[test]
fn renders_a_formatted_visible_input_and_a_hidden_carrier() {
    let field = MaskInput::make("phone", PHONE)
        .label("Phone")
        .required()
        .live();
    let html = render_with(&field, json!({"phone": "5551234567"}), true);
    let visible = input(&html, "data-livecell-mask");
    for expected in [
        "id=\"phone\"",
        "class=\"kxed-input kxed-mask-input\"",
        "type=\"text\"",
        "value=\"(555) 123-4567\"",
        "maxlength=\"14\"",
        "inputmode=\"numeric\"",
        "placeholder=\"(___) ___-____\"",
        "data-livecell-mask=\"(999) 999-9999\"",
        " required",
    ] {
        assert!(visible.contains(expected), "{expected}: {visible}");
    }
    assert!(!visible.contains("name="), "{visible}");
    assert!(!visible.contains("data-livecell-model"), "{visible}");
    assert!(!visible.contains("data-livecell-rules"), "{visible}");
    assert!(html.contains("for=\"phone\""), "{html}");

    let carrier = input(&html, "data-kxed-carrier");
    for expected in [
        "id=\"phone-value\"",
        "name=\"phone\"",
        "value=\"(555) 123-4567\"",
        " hidden",
        "data-livecell-model=\"field:phone\"",
        "data-livecell-restore=\"field:phone\"",
        "data-livecell-rules=",
    ] {
        assert!(carrier.contains(expected), "{expected}: {carrier}");
    }
    assert!(!carrier.contains(" required "), "{carrier}");
    assert!(!carrier.contains("placeholder"), "{carrier}");
}

#[test]
fn unmasked_fields_carry_and_submit_the_raw_value() {
    let field = MaskInput::make("phone", PHONE).unmasked();
    let html = render_with(&field, json!({"phone": "(555) 123-4567"}), false);
    assert!(
        input(&html, "data-livecell-mask").contains("value=\"(555) 123-4567\""),
        "{html}"
    );
    assert!(
        input(&html, "data-livecell-mask").contains("data-kxed-mask-unmasked"),
        "{html}"
    );
    assert!(
        input(&html, "data-kxed-carrier").contains("value=\"5551234567\""),
        "{html}"
    );

    let dehydrator = Dehydrator::new().field(&field);
    assert_eq!(
        dehydrator.apply(&json!({"phone": "(555) 123-4567"})),
        json!({"phone": "5551234567"})
    );
    assert_eq!(
        dehydrator.apply(&json!({"phone": "5551234567"})),
        json!({"phone": "5551234567"})
    );
}

#[test]
fn submissions_are_normalized_to_the_formatted_value_by_default() {
    let field = MaskInput::make("phone", PHONE);
    let dehydrator = Dehydrator::new().field(&field);
    assert_eq!(
        dehydrator.apply(&json!({"phone": "5551234567"})),
        json!({"phone": "(555) 123-4567"})
    );
    assert_eq!(
        dehydrator.apply(&json!({"phone": "(555) 123-4567"})),
        json!({"phone": "(555) 123-4567"})
    );
    assert_eq!(
        dehydrator.apply(&json!({"phone": ""})),
        json!({"phone": ""})
    );
    assert_eq!(dehydrator.apply(&json!({"other": 1})), json!({"other": 1}));

    let declared = MaskInput::make("phone", PHONE).value("5550001111");
    let html = render_with(&declared, json!({}), false);
    assert!(
        input(&html, "data-kxed-carrier").contains("value=\"(555) 000-1111\""),
        "{html}"
    );
}

#[test]
fn the_server_rejects_values_that_do_not_match_the_mask() {
    let field = MaskInput::make("phone", PHONE).label("Phone");
    let message = vec!["The Phone field does not match the format (999) 999-9999".to_string()];
    for invalid in ["555123", "(555) 123-456a", "555-123-4567", "   "] {
        assert_eq!(
            errors(&field, json!({"phone": invalid})),
            message,
            "{invalid}"
        );
    }
    assert_eq!(errors(&field, json!({"phone": ["5551234567"]})), message);
    assert_eq!(
        errors(&field, json!({"phone": {"number": "5551234567"}})),
        message
    );
    assert!(errors(&field, json!({"phone": "(555) 123-4567"})).is_empty());
    assert!(errors(&field, json!({"phone": "5551234567"})).is_empty());
    assert!(errors(&field, json!({"phone": ""})).is_empty());
    assert_eq!(
        errors(&field.required(), json!({"phone": ""})),
        vec!["The Phone field is required".to_string()]
    );

    let invalid = render_with(
        &MaskInput::make("phone", PHONE),
        json!({"phone": "12ab"}),
        false,
    );
    assert!(
        input(&invalid, "data-livecell-mask").contains("value=\"12ab\""),
        "{invalid}"
    );
    assert!(
        input(&invalid, "data-kxed-carrier").contains("value=\"12ab\""),
        "{invalid}"
    );
}

#[test]
fn disabled_fields_render_inert_and_leave_the_submission() {
    let field = MaskInput::make("phone", PHONE).disabled().live();
    let html = render_with(&field, json!({"phone": "5551234567"}), true);
    assert!(
        input(&html, "data-livecell-mask").contains(" disabled"),
        "{html}"
    );
    assert!(
        input(&html, "data-kxed-carrier").contains(" disabled"),
        "{html}"
    );
    assert!(!html.contains("data-livecell-restore"), "{html}");
    let submitted = Dehydrator::new()
        .field(&field)
        .apply(&json!({"phone": "5551234567"}));
    assert_eq!(submitted, json!({}));
}

#[test]
fn values_masks_and_errors_are_escaped() {
    let field = MaskInput::make("phone", "9\"<9")
        .label("<i>Phone</i>")
        .error("<b>bad</b>");
    let html = render_with(&field, json!({"phone": "\"><script>"}), false);
    assert!(!html.contains("<script>"), "{html}");
    assert!(!html.contains("<b>"), "{html}");
    assert!(!html.contains("<i>"), "{html}");
    assert!(
        html.contains("data-livecell-mask=\"9&quot;&lt;9\""),
        "{html}"
    );
    assert!(
        html.contains("value=\"&quot;&gt;&lt;script&gt;\""),
        "{html}"
    );
    assert!(
        input(&html, "data-livecell-mask").contains("aria-invalid=\"true\""),
        "{html}"
    );
    assert!(
        !input(&html, "data-kxed-carrier").contains("aria-invalid"),
        "{html}"
    );
}

#[test]
fn mask_patterns_require_slot_characters_not_literal_zeros() {
    // 掩码里 0 是字面量而非数字槽位，误写 "(000) 000-0000" 会导致输入任何数字都被丢弃。
    assert_eq!(Mask::parse("(000) 000-0000").slot_count(), 0);
    for valid in [
        "(999) 999-9999",
        "999 9999 9999",
        "999-9999",
        "aa-9999",
        "9999-99-99",
    ] {
        let mask = Mask::parse(valid);
        assert!(mask.slot_count() > 0, "{valid} must have at least one slot");
        assert!(mask.placeholder('_').contains('_'), "{valid}");
    }
}
