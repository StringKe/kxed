use super::{Transfer, TransferItem};
use crate::sdui::schema::{ClosureCtx, Validator, validation::Rule};
use crate::sdui::{RenderOperation, SchemaComponentExt, Size, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn render_with(field: &Transfer, state: Value) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    field.render_schema_to_string(&ctx)
}

fn members() -> Transfer {
    Transfer::make("members").items([
        TransferItem::new("1", "Alice"),
        TransferItem::new("2", "Bob"),
        TransferItem::new("3", "Carol").disabled(),
        TransferItem::new("4", "Dave"),
    ])
}

#[test]
fn validation_only_accepts_ids_from_the_data_source() {
    let field = members();
    assert!(
        Validator::new()
            .field(&field)
            .is_valid(&json!({"members": ["1", "4"]}))
    );
    assert!(Validator::new().field(&field).is_valid(&json!({})));
    let errors = Validator::new()
        .field(&field)
        .run(&json!({"members": ["1", "99"]}));
    assert_eq!(
        errors.get("members"),
        Some(&vec![
            "The members field contains an unknown item 99".to_string()
        ])
    );
    let shape = Validator::new()
        .field(&field)
        .run(&json!({"members": [{"id": "1"}]}));
    assert_eq!(
        shape.get("members"),
        Some(&vec![
            "The members field contains an invalid selection; choose again".to_string()
        ])
    );
}

#[test]
fn remote_sources_validate_through_contains_with_and_keep_author_rules() {
    let field = Transfer::make("members")
        .rule(Rule::custom(|value, _| {
            match value.and_then(Value::as_array).map_or(0, Vec::len) {
                0..=2 => Ok(()),
                _ => Err("too many".to_string()),
            }
        }))
        .items_with(|_| vec![TransferItem::new("1", "Alice")])
        .contains_with(|id, _| id.parse::<u32>().is_ok_and(|id| id < 1000));
    assert!(
        Validator::new()
            .field(&field)
            .is_valid(&json!({"members": ["1", "999"]}))
    );
    assert!(
        !Validator::new()
            .field(&field)
            .is_valid(&json!({"members": ["abc"]}))
    );
    let too_many = Validator::new()
        .field(&field)
        .run(&json!({"members": ["1", "2", "3"]}));
    assert_eq!(too_many.get("members"), Some(&vec!["too many".to_string()]));
}

#[test]
fn render_splits_items_between_panels_and_exposes_group_semantics() {
    let html = render_with(&members(), json!({"members": ["2"]}));
    assert!(html.contains("role=\"group\""), "{html}");
    // group 角色不认 aria-required。
    let required = render_with(&members().required(), json!({}));
    assert!(!required.contains("aria-required"), "{required}");
    assert!(
        required.contains("aria-describedby=\"members-required\""),
        "{required}"
    );
    assert!(required.contains("id=\"members-required\""), "{required}");
    assert!(
        html.contains("data-livecell-transfer=\"members\""),
        "{html}"
    );
    assert!(
        html.contains("data-kxed-value=\"[&quot;2&quot;]\""),
        "{html}"
    );
    assert!(html.contains("transfer:members:source:1"), "{html}");
    assert!(!html.contains("transfer:members:source:2"), "{html}");
    assert!(html.contains("transfer:members:target:2"), "{html}");
    assert!(
        html.contains("aria-labelledby=\"members-source-title\""),
        "{html}"
    );
    assert!(html.contains("aria-label=\"Select all Source\""), "{html}");
    assert!(
        html.contains("data-kxed-transfer-move=\"target\""),
        "{html}"
    );
    assert!(
        html.contains("data-kxed-transfer-move=\"source\""),
        "{html}"
    );
    assert!(html.contains("aria-label=\"Move to Target\""), "{html}");
    let carol = html.split("transfer:members:source:3").nth(1).unwrap();
    assert!(
        carol[..carol.find("</li>").unwrap()].contains(" disabled"),
        "{html}"
    );
}

#[test]
fn static_sources_search_and_page_on_the_server() {
    let field = members().searchable().page_size(1usize);
    let html = render_with(&field, json!({"members:search": "a"}));
    assert!(
        html.contains("data-livecell-model=\"field:members:search\""),
        "{html}"
    );
    assert!(html.contains("transfer:members:source:1"), "{html}");
    assert!(!html.contains("transfer:members:source:2"), "{html}");
    assert!(
        html.contains("data-livecell-click=\"$field.loadMore\""),
        "{html}"
    );

    let next = render_with(&field, json!({"members:search": "a", "members:page": 1}));
    assert!(next.contains("transfer:members:source:3"), "{next}");
    let last = render_with(&field, json!({"members:search": "a", "members:page": 2}));
    assert!(last.contains("transfer:members:source:4"), "{last}");
    assert!(!last.contains("$field.loadMore"), "{last}");
}

#[test]
fn one_way_mode_removes_single_items_with_the_complete_next_value() {
    let html = render_with(&members().one_way(), json!({"members": ["1", "4"]}));
    assert!(
        !html.contains("data-kxed-transfer-move=\"source\""),
        "{html}"
    );
    assert!(html.contains("aria-label=\"Remove Alice\""), "{html}");
    assert!(
        html.contains("[&quot;members&quot;,[&quot;4&quot;]]"),
        "{html}"
    );
    assert!(
        html.contains("[&quot;members&quot;,[&quot;1&quot;]]"),
        "{html}"
    );
}

#[test]
fn disabled_readonly_and_size_reach_the_markup() {
    for field in [members().disabled(), members().readonly()] {
        let html = render_with(&field, json!({"members": ["1"]}));
        assert!(!html.contains("data-livecell-transfer="), "{html}");
        assert!(!html.contains("data-kxed-transfer-item"), "{html}");
        assert!(!html.contains("data-kxed-transfer-move"), "{html}");
    }
    let html = render_with(&members().size(Size::Md).error("bad"), json!({}));
    assert!(html.contains("data-kxed-size=\"md\""), "{html}");
    assert!(html.contains("aria-invalid=\"true\""), "{html}");
}
