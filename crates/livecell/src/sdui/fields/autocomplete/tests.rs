use super::{Autocomplete, AutocompleteOption};
use crate::sdui::fields::tests::error_row;
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{RenderOperation, SchemaComponentExt, Size, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn render_with(field: &Autocomplete, state: Value) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = field.render_schema_to_string(&ctx);
    crate::sdui::csp_subset::assert_csp_subset(&html);
    html
}

fn cities() -> Autocomplete {
    Autocomplete::make("city").suggestions([
        AutocompleteOption::new("Hangzhou"),
        AutocompleteOption::new("Harbin"),
        AutocompleteOption::new("Shanghai"),
        AutocompleteOption::new("Haikou").disabled(),
    ])
}

#[test]
fn the_input_is_a_combobox_that_owns_a_server_rendered_listbox() {
    let html = render_with(&cities(), json!({"city": "ha"}));
    assert!(html.contains("role=\"combobox\""), "{html}");
    assert!(html.contains("aria-controls=\"city-listbox\""), "{html}");
    assert!(html.contains("aria-autocomplete=\"list\""), "{html}");
    assert!(html.contains("aria-haspopup=\"listbox\""), "{html}");
    assert!(html.contains("x-bind:aria-expanded="), "{html}");
    assert!(
        html.contains("data-livecell-combobox=\"city-listbox\""),
        "{html}"
    );
    assert!(html.contains("id=\"city-listbox\""), "{html}");
    assert!(html.contains("role=\"listbox\""), "{html}");
    assert!(
        html.contains("data-livecell-model=\"field:city\""),
        "{html}"
    );
    assert!(html.contains("autocomplete=\"off\""), "{html}");
}

#[test]
fn static_suggestions_are_filtered_by_the_stored_text_and_pick_through_field_select() {
    let html = render_with(&cities(), json!({"city": "ha"}));
    assert!(html.contains(">Hangzhou<"), "{html}");
    assert!(html.contains(">Harbin<"), "{html}");
    assert!(html.contains(">Shanghai<"), "{html}");
    assert!(
        html.contains("data-livecell-click=\"$field.select\""),
        "{html}"
    );
    assert!(
        html.contains("[&quot;city&quot;,&quot;Harbin&quot;]"),
        "{html}"
    );
    assert!(html.contains("aria-disabled=\"true\""), "{html}");
    assert!(
        !html.contains("[&quot;city&quot;,&quot;Haikou&quot;]"),
        "{html}"
    );

    let narrowed = render_with(&cities(), json!({"city": "harb"}));
    assert!(narrowed.contains(">Harbin<"), "{narrowed}");
    assert!(!narrowed.contains(">Hangzhou<"), "{narrowed}");
}

#[test]
fn remote_options_are_rendered_as_returned_and_empty_results_announce_status() {
    let field = Autocomplete::make("q").options_with(|ctx| {
        let text = ctx.state().unwrap_or_default().to_string();
        vec![AutocompleteOption::new(format!("{text}-remote")).label("Remote hit")]
    });
    let html = render_with(&field, json!({"q": "abc"}));
    assert!(html.contains(">Remote hit<"), "{html}");
    assert!(html.contains("&quot;abc-remote&quot;"), "{html}");

    let silent = render_with(&cities(), json!({"city": "zzz"}));
    assert!(!silent.contains("data-kxed-say"), "{silent}");
    assert!(silent.contains(" hidden"), "{silent}");
    assert!(html.contains("data-kxed-results=\"\""), "{html}");

    let empty = render_with(&cities().empty_message("Nothing"), json!({"city": "zzz"}));
    assert!(empty.contains("data-kxed-say=\"\""), "{empty}");
    assert!(empty.contains("Nothing"), "{empty}");
}

#[test]
fn disabled_and_readonly_fields_render_a_plain_input_without_the_popup() {
    for field in [cities().disabled(), cities().readonly()] {
        let html = render_with(&field, json!({"city": "ha"}));
        assert!(!html.contains("role=\"combobox\""), "{html}");
        assert!(!html.contains("role=\"listbox\""), "{html}");
        assert!(!html.contains("$field.select"), "{html}");
    }
    let disabled = render_with(&cities().disabled(), json!({}));
    assert!(disabled.contains(" disabled"), "{disabled}");
    let readonly = render_with(&cities().readonly(), json!({}));
    assert!(readonly.contains(" readonly"), "{readonly}");
}

#[test]
fn size_and_error_reach_the_markup() {
    let html = render_with(&cities().size(Size::Xs).error("Pick a city"), json!({}));
    assert!(html.contains("data-kxed-size=\"xs\""), "{html}");
    assert!(html.contains("aria-invalid=\"true\""), "{html}");
    assert!(!error_row(&html, "city").contains(" hidden"), "{html}");
    assert!(html.contains("Pick a city"), "{html}");
}
