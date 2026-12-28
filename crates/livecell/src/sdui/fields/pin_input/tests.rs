use super::PinInput;
use crate::sdui::fields::tests::error_row;
use crate::sdui::schema::{ClosureCtx, Dehydrator, Validator};
use crate::sdui::{RenderOperation, SchemaComponentExt, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn render_with(field: &PinInput, state: Value, restore: bool) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, restore);
    field.render_schema_to_string(&ctx)
}

fn inputs<'a>(html: &'a str, marker: &str) -> Vec<&'a str> {
    html.split("<input")
        .skip(1)
        .map(|tag| tag.split('>').next().unwrap_or(tag))
        .filter(|tag| tag.contains(marker))
        .collect()
}

fn errors(field: &PinInput, state: Value) -> Vec<String> {
    Validator::new()
        .field(field)
        .run(&state)
        .remove("code")
        .unwrap_or_default()
}

#[test]
fn renders_one_cell_per_character_and_a_hidden_carrier() {
    let field = PinInput::make("code")
        .label("Code")
        .length(6)
        .required()
        .live();
    let html = render_with(&field, json!({"code": "12"}), true);
    let cells = inputs(&html, "data-kxed-pin-index");
    assert_eq!(cells.len(), 6, "{html}");
    assert!(html.contains("role=\"group\""), "{html}");
    assert!(html.contains("aria-label=\"Code\""), "{html}");
    assert!(
        html.contains("data-livecell-pin=\"alphanumeric\""),
        "{html}"
    );
    assert!(html.contains("for=\"code\""), "{html}");
    assert!(cells[0].contains("id=\"code\""), "{}", cells[0]);
    assert!(cells[5].contains("id=\"code-5\""), "{}", cells[5]);
    assert!(cells[0].contains("value=\"1\""), "{}", cells[0]);
    assert!(cells[1].contains("value=\"2\""), "{}", cells[1]);
    assert!(cells[2].contains("value=\"\""), "{}", cells[2]);
    assert!(cells[0].contains("autocomplete=\"one-time-code\""));
    assert!(cells[1].contains("autocomplete=\"off\""));
    assert!(cells[3].contains("aria-label=\"Character 4 of 6\""));
    for cell in &cells {
        assert!(
            cell.contains("class=\"kxed-input kxed-pin-cell\""),
            "{cell}"
        );
        assert!(cell.contains("inputmode=\"text\""), "{cell}");
        assert!(cell.contains("type=\"text\""), "{cell}");
        assert!(cell.contains(" required"), "{cell}");
        assert!(!cell.contains("name="), "{cell}");
        assert!(!cell.contains("data-livecell-model"), "{cell}");
        assert!(!cell.contains("data-livecell-restore"), "{cell}");
        assert!(!cell.contains("data-livecell-rules"), "{cell}");
    }
    let carrier = inputs(&html, "data-kxed-carrier");
    assert_eq!(carrier.len(), 1, "{html}");
    for expected in [
        "data-livecell-rules=",
        "id=\"code-value\"",
        "name=\"code\"",
        "value=\"12\"",
        " hidden",
        "data-livecell-model=\"field:code\"",
        "data-livecell-restore=\"field:code\"",
    ] {
        assert!(carrier[0].contains(expected), "{expected}: {}", carrier[0]);
    }
    assert!(!carrier[0].contains("class="), "{}", carrier[0]);
    assert!(!carrier[0].contains(" required "), "{}", carrier[0]);
}

#[test]
fn empty_cells_show_the_circle_placeholder_unless_authored() {
    let html = render_with(&PinInput::make("code").length(3), json!({}), false);
    for cell in inputs(&html, "data-kxed-pin-index") {
        assert!(cell.contains("placeholder=\"○\""), "{cell}");
    }
    let html = render_with(
        &PinInput::make("code").length(3).placeholder("-"),
        json!({}),
        false,
    );
    for cell in inputs(&html, "data-kxed-pin-index") {
        assert!(cell.contains("placeholder=\"-\""), "{cell}");
        assert!(!cell.contains("○"), "{cell}");
    }
}

#[test]
fn alphanumeric_masked_cells_drop_one_time_code_on_request() {
    let field = PinInput::make("code")
        .alphanumeric()
        .mask()
        .without_one_time_code()
        .cell_label(|index, length| format!("第 {index} 位，共 {length} 位"));
    let html = render_with(&field, json!({"code": "a1"}), true);
    assert!(
        html.contains("data-livecell-pin=\"alphanumeric\""),
        "{html}"
    );
    assert!(!html.contains("one-time-code"), "{html}");
    assert!(!html.contains("data-livecell-restore"), "{html}");
    assert!(html.contains("aria-label=\"第 2 位，共 4 位\""), "{html}");
    for cell in inputs(&html, "data-kxed-pin-index") {
        assert!(cell.contains("type=\"password\""), "{cell}");
        assert!(cell.contains("inputmode=\"text\""), "{cell}");
        assert!(cell.contains("pattern=\"[A-Za-z0-9]\""), "{cell}");
    }
}

#[test]
fn stored_values_round_trip_through_render_validation_and_dehydration() {
    let field = PinInput::make("code").value("0000");
    let state = json!({"code": "4821"});
    let html = render_with(&field, state.clone(), false);
    let values: Vec<bool> = inputs(&html, "data-kxed-pin-index")
        .iter()
        .zip(["4", "8", "2", "1"])
        .map(|(cell, digit)| cell.contains(&format!("value=\"{digit}\"")))
        .collect();
    assert_eq!(values, vec![true; 4], "{html}");
    assert!(errors(&field, state.clone()).is_empty());
    assert_eq!(Dehydrator::new().field(&field).apply(&state), state);

    let declared = render_with(&field, json!({}), false);
    assert!(
        inputs(&declared, "data-kxed-carrier")[0].contains("value=\"0000\""),
        "{declared}"
    );
}

#[test]
fn the_server_rejects_wrong_length_and_characters_regardless_of_the_browser() {
    let field = PinInput::make("code").label("Code").length(4).numeric();
    assert_eq!(
        errors(&field, json!({"code": "12"})),
        vec!["The Code field must be 4 characters".to_string()]
    );
    assert_eq!(
        errors(&field, json!({"code": "12a4"})),
        vec!["The Code field must only contain digits".to_string()]
    );
    assert_eq!(
        errors(&field, json!({"code": "    "})),
        vec!["The Code field must only contain digits".to_string()]
    );
    assert_eq!(
        errors(&field, json!({"code": ["1", "2", "3", "4"]})).len(),
        2
    );
    assert!(errors(&field, json!({"code": ""})).is_empty());
    assert!(errors(&field, json!({})).is_empty());
    assert_eq!(
        errors(&field.required(), json!({"code": ""})),
        vec!["The Code field is required".to_string()]
    );

    let letters = PinInput::make("code")
        .label("Code")
        .length(6)
        .alphanumeric();
    assert!(errors(&letters, json!({"code": "aB3xY9"})).is_empty());
    assert_eq!(
        errors(&letters, json!({"code": "aB3-Y9"})),
        vec!["The Code field must only contain letters and numbers".to_string()]
    );

    let reordered = PinInput::make("code").alphanumeric().length(2).numeric();
    assert_eq!(
        errors(&reordered, json!({"code": "a1"})),
        vec!["The code field must only contain digits".to_string()]
    );
}

#[test]
fn disabled_cells_and_carrier_stay_out_of_the_submission() {
    let field = PinInput::make("code").disabled().live();
    let html = render_with(&field, json!({"code": "1234"}), true);
    for input in inputs(&html, "") {
        assert!(input.contains(" disabled"), "{input}");
    }
    assert!(!html.contains("data-livecell-restore"), "{html}");
    let submitted = Dehydrator::new()
        .field(&field)
        .apply(&json!({"code": "9999", "other": 1}));
    assert_eq!(submitted, json!({"other": 1}));
}

#[test]
fn errors_mark_every_cell_invalid_but_not_the_carrier() {
    let field = PinInput::make("code").error("Wrong code");
    let html = render_with(&field, json!({}), false);
    assert!(!error_row(&html, "code").contains(" hidden"), "{html}");
    for cell in inputs(&html, "data-kxed-pin-index") {
        assert!(cell.contains("aria-invalid=\"true\""), "{cell}");
        assert!(cell.contains("aria-describedby=\"code-error\""), "{cell}");
    }
    let carrier = inputs(&html, "data-kxed-carrier");
    assert!(!carrier[0].contains("aria-invalid"), "{}", carrier[0]);
    assert!(
        html.contains("><!--kx:t-->Wrong code<!--/kx:t--></p>"),
        "{html}"
    );
}

#[test]
fn values_and_labels_are_attribute_escaped() {
    let field = PinInput::make("code").alphanumeric().label("<b>PIN</b>");
    let html = render_with(&field, json!({"code": "<\"&'"}), false);
    assert!(!html.contains("<b>"), "{html}");
    assert!(!html.contains("value=\"<\""), "{html}");
    assert!(html.contains("value=\"&lt;\""), "{html}");
    assert!(html.contains("value=\"&quot;\""), "{html}");
    assert!(html.contains("value=\"&lt;&quot;&amp;&#39;\""), "{html}");
    assert!(
        html.contains("aria-label=\"&lt;b&gt;PIN&lt;/b&gt;\""),
        "{html}"
    );
}
