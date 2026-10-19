use super::{KeyValue, KeyValueEntry};

fn headers() -> KeyValue {
    KeyValue::make("headers").entries([
        KeyValueEntry::new("accept", "application/json"),
        KeyValueEntry::new("cache", "no-store"),
    ])
}

#[test]
fn column_headings_keep_a_third_cell_so_the_action_column_lines_up() {
    let html = headers().key_label("Header").render().into_string();
    assert!(html.contains("class=\"kxed-key-value-head\""), "{html}");
    assert!(
        html.contains("class=\"kxed-key-value-heading\">Header<"),
        "{html}"
    );
    assert_eq!(html.matches("kxed-key-value-heading").count(), 3, "{html}");

    let bare = headers().render().into_string();
    assert!(!bare.contains("kxed-key-value-head"), "{bare}");
}

#[test]
fn locked_keys_stay_readonly_while_values_keep_taking_input() {
    let html = headers()
        .without_key_editing()
        .live()
        .render()
        .into_string();
    // 两行各锁一个键输入框，值输入框不带 readonly。
    assert_eq!(html.matches(" readonly").count(), 2, "{html}");
    assert!(
        html.contains("data-livecell-model=\"field:headers.0.value\""),
        "{html}"
    );

    let open = headers().live().render().into_string();
    assert!(!open.contains(" readonly"), "{open}");
}

#[test]
fn reordering_targets_the_owning_array_and_stops_at_the_edges() {
    let html = headers().reorderable().render().into_string();
    assert_eq!(html.matches("aria-label=\"Move up\"").count(), 1, "{html}");
    assert_eq!(
        html.matches("aria-label=\"Move down\"").count(),
        1,
        "{html}"
    );
    assert!(
        html.contains(
            "data-livecell-params=\"[&quot;headers&quot;,0,1,{&quot;id&quot;:&quot;1&quot;}]\""
        ),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-click=\"$field.reorder\""),
        "{html}"
    );

    let fixed = headers().render().into_string();
    assert!(!fixed.contains("aria-label=\"Move up\""), "{fixed}");
}

#[test]
fn row_buttons_share_one_actions_cell_whatever_the_row_position() {
    let html = headers().reorderable().render().into_string();
    assert_eq!(
        html.matches("class=\"kxed-key-value-actions\"").count(),
        2,
        "{html}"
    );
    for row in html.split("class=\"kxed-key-value-row\"").skip(1) {
        let actions = row.find("kxed-key-value-actions").expect("actions cell");
        let delete = row.find("aria-label=\"Remove entry\"").expect("delete");
        assert!(actions < delete, "{row}");
    }
}

#[test]
fn add_action_label_writes_the_same_slot_as_add_label() {
    let html = headers()
        .add_action_label("New header")
        .render()
        .into_string();
    assert!(html.contains("New header"), "{html}");
}
