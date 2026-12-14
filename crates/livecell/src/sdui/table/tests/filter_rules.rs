use super::support::update;
use crate::sdui::table::query::{
    FilterCondition, FilterMatch, FilterOp, TableCapabilities, TableQuery, MAX_FILTER_RULES,
};
use crate::sdui::table::records::{list_input, MemoryRecords};
use crate::sdui::table::state::{
    FilterMode, TableEvent, TableState, DRAFT_FILTER_MATCH, FILTER_ADD_CONDITION,
    FILTER_CLEAR_CONDITIONS, FILTER_MODE, FILTER_REMOVE_CONDITION, FILTER_RESET, FILTER_SUBMIT,
    KEY_FILTER_MODE,
};
use crate::sdui::table::url::{TableUrl, KEY_FILTER_MATCH, KEY_FILTER_RULES};
use crate::sdui::{ComponentEvent, ComponentOperation};
use serde_json::{json, Value};
use std::sync::Arc;

fn call_params(target: &str, params: Vec<Value>) -> ComponentEvent {
    ComponentEvent {
        target: target.to_string(),
        payload: json!({}),
        operation: ComponentOperation::Call {
            params,
            metadata: Value::Null,
        },
    }
}

fn capabilities() -> TableCapabilities {
    TableCapabilities::new()
        .filters(["status"])
        .advanced_filter("status", [FilterOp::Eq, FilterOp::Ne, FilterOp::In])
        .advanced_filter(
            "amount",
            [FilterOp::Gt, FilterOp::Between, FilterOp::IsNull],
        )
        .advanced_filter("name", [FilterOp::Prefix, FilterOp::Contains])
        .with_allow_filter_or(true)
        .with_max_filter_conditions(3)
}

#[test]
fn filter_condition_constructors_and_effectiveness() {
    assert!(FilterCondition::eq("status", "open").is_effective());
    assert!(FilterCondition::ne("status", "closed").is_effective());
    assert!(FilterCondition::in_values("status", ["open", "pending"]).is_effective());
    assert!(FilterCondition::not_in_values("status", ["deleted"]).is_effective());
    assert!(FilterCondition::gt("amount", 10).is_effective());
    assert!(FilterCondition::gte("amount", 10).is_effective());
    assert!(FilterCondition::lt("amount", 99).is_effective());
    assert!(FilterCondition::lte("amount", 99).is_effective());
    assert!(FilterCondition::between("amount", 10, 99).is_effective());
    assert!(FilterCondition::prefix("name", "al").is_effective());
    assert!(FilterCondition::contains("name", "li").is_effective());
    assert!(FilterCondition::is_null("deleted_at").is_effective());
    assert!(FilterCondition::is_not_null("deleted_at").is_effective());

    assert!(!FilterCondition::eq("   ", "open").is_effective());
    assert!(!FilterCondition::eq("status", "").is_effective());
    assert!(!FilterCondition::in_values("status", Vec::<String>::new()).is_effective());
    assert!(!FilterCondition::new("amount", FilterOp::Between).is_effective());
    assert!(FilterCondition::new("amount", FilterOp::Between)
        .with_value(10)
        .is_effective());
}

#[test]
fn table_query_and_capabilities_handle_conditions() {
    let mut query = TableQuery::new()
        .with_page(4)
        .with_condition(FilterCondition::eq("status", "open"))
        .with_filter_match(FilterMatch::Any);
    assert_eq!(query.page(), 1);
    assert_eq!(query.conditions().len(), 1);
    assert_eq!(query.filter_match(), FilterMatch::Any);

    let other = TableQuery::new()
        .with_condition(FilterCondition::eq("status", "open"))
        .with_filter_match(FilterMatch::All);
    assert!(!query.has_same_data(&other));

    query.add_condition(FilterCondition::gt("amount", 100));
    assert_eq!(query.conditions().len(), 2);
    query.remove_condition(0);
    assert_eq!(query.conditions(), &[FilterCondition::gt("amount", 100)]);
    query.clear_conditions();
    assert!(query.conditions().is_empty());

    query.set_conditions(vec![FilterCondition::is_null("amount")]);
    query.set_filter_match(FilterMatch::Any);
    query.reset_filters_to(&TableQuery::new());
    assert!(query.conditions().is_empty());
    assert_eq!(query.filter_match(), FilterMatch::All);

    let defaults_cap = TableCapabilities::new();
    assert_eq!(defaults_cap.max_filter_conditions(), MAX_FILTER_RULES);
    assert!(!defaults_cap.allows_filter_or());

    let merged = defaults_cap.merge(capabilities());
    assert!(merged.allows_advanced_filter("status", FilterOp::In));
    assert!(!merged.allows_advanced_filter("status", FilterOp::Contains));
    assert_eq!(
        merged.allowed_filter_ops("name").map(|s| s.len()),
        Some(2)
    );
    assert!(merged.allows_filter_or());
    assert_eq!(merged.max_filter_conditions(), 3);
}

#[test]
fn url_round_trips_and_enforces_capabilities() {
    let url = TableUrl::new("orders").with_capabilities(capabilities());
    let defaults = TableQuery::new();
    let query = defaults
        .clone()
        .with_condition(FilterCondition::eq("status", "open"))
        .with_condition(FilterCondition::between("amount", 10, 50))
        .with_filter_match(FilterMatch::Any);

    let encoded = url.encode("", &query, &defaults);
    assert!(encoded.contains("orders_fc="));
    assert!(encoded.contains("orders_fm=any"));
    assert_eq!(url.decode(&encoded, &defaults), query);

    // 不允许 OR 时不输出 fm 且解码忽略 fm
    let no_or_url = TableUrl::new("orders").with_capabilities(
        TableCapabilities::new()
            .advanced_filter("status", [FilterOp::Eq])
            .with_max_filter_conditions(1),
    );
    let encoded_no_or = no_or_url.encode("", &query, &defaults);
    assert!(!encoded_no_or.contains("orders_fm="));
    let decoded = no_or_url.decode(
        "orders_fm=any&orders_fc=[{\"field\":\"status\",\"op\":\"eq\",\"value\":\"open\"},{\"field\":\"status\",\"op\":\"eq\",\"value\":\"closed\"},{\"field\":\"secret\",\"op\":\"eq\",\"value\":\"x\"}]",
        &defaults,
    );
    assert_eq!(decoded.filter_match(), FilterMatch::All);
    assert_eq!(
        decoded.conditions(),
        &[FilterCondition::eq("status", "open")]
    );

    // 清空默认条件时写出 empty orders_fc= 并在回解时清除默认值
    let with_default_cond =
        TableQuery::new().with_condition(FilterCondition::eq("status", "open"));
    let cleared_url = url.encode("", &TableQuery::new(), &with_default_cond);
    assert!(cleared_url.contains(&format!("orders_{KEY_FILTER_RULES}=")));
    assert_eq!(url.decode(&cleared_url, &with_default_cond), TableQuery::new());
    let _ = KEY_FILTER_MATCH;
}

#[test]
fn state_drafts_events_and_links_manage_advanced_conditions() {
    let mut table = TableState::new("orders", Arc::new(MemoryRecords::new([])))
        .declare(capabilities());
    table.read_location("/orders", None);
    assert_eq!(table.filter_mode(), FilterMode::Simple);

    let mode_target = table.filter_mode_target();
    assert_eq!(
        table.apply_event(&update(&mode_target, json!("advanced"))),
        TableEvent::Unchanged
    );
    assert_eq!(table.filter_mode(), FilterMode::Advanced);

    let action = table.filters_action();
    assert_eq!(
        table.apply_event(&call_params(&action, vec![json!(FILTER_ADD_CONDITION)])),
        TableEvent::Unchanged
    );
    assert_eq!(table.effective_conditions().len(), 1);

    table.apply_event(&update(
        &table.draft_condition_field_target(0),
        json!("status"),
    ));
    table.apply_event(&update(&table.draft_condition_op_target(0), json!("in")));
    table.apply_event(&update(
        &table.draft_condition_val_target(0),
        json!(["open", "pending"]),
    ));
    table.apply_event(&update(
        &table.field_target(DRAFT_FILTER_MATCH),
        json!("any"),
    ));

    assert_eq!(
        table.apply_event(&call_params(&action, vec![json!(FILTER_SUBMIT)])),
        TableEvent::Reload
    );
    assert_eq!(
        table.query().conditions(),
        &[FilterCondition::in_values("status", ["open", "pending"])]
    );
    assert_eq!(table.query().filter_match(), FilterMatch::Any);
    assert!(!table.has_condition_drafts());

    // clear_condition_url 与 clear_all_filters_url
    assert_eq!(table.clear_condition_url(0), "/orders?orders_fm=any");
    assert_eq!(table.clear_all_filters_url(), "/orders");

    // remove_condition & clear_conditions & mode call
    table.apply_event(&call_params(
        &action,
        vec![json!(FILTER_ADD_CONDITION), json!("amount")],
    ));
    assert_eq!(table.effective_conditions().len(), 2);
    table.apply_event(&call_params(
        &action,
        vec![json!(FILTER_REMOVE_CONDITION), json!(0)],
    ));
    assert_eq!(table.effective_conditions().len(), 1);
    table.apply_event(&call_params(
        &action,
        vec![json!(FILTER_CLEAR_CONDITIONS)],
    ));
    assert!(table.effective_conditions().is_empty());
    table.apply_event(&call_params(
        &action,
        vec![json!(FILTER_MODE), json!("simple")],
    ));
    assert_eq!(table.filter_mode(), FilterMode::Simple);
    table.apply_event(&call_params(&action, vec![json!(FILTER_RESET)]));
    assert_eq!(table.query().conditions(), &[]);
    assert_eq!(table.query().filter_match(), FilterMatch::All);

    let _ = KEY_FILTER_MODE;
}

#[test]
fn list_input_includes_filter_rules_and_match_when_set() {
    let empty = list_input(&TableQuery::new());
    assert!(!empty.contains_key("filter_rules"));
    assert!(!empty.contains_key("filter_match"));

    let query = TableQuery::new()
        .with_condition(FilterCondition::between("amount", 10, 50))
        .with_filter_match(FilterMatch::Any);
    let input = list_input(&query);
    assert_eq!(
        input.get("filter_rules"),
        Some(&json!([{"field": "amount", "op": "between", "value": 10, "value_to": 50}]))
    );
    assert_eq!(input.get("filter_match"), Some(&json!("any")));
}
