use crate::procedure::description::merge_all_of;
use crate::procedure::registry::{check_bound_fields, check_names};
use crate::procedure::schema::normalize;
use crate::procedure::{
    Access, Delivery, Id, ListInput, Position, ProcedureDescriptor, ProcedureKind, WithId,
    schema_of,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
struct Form {
    title: String,
    qty: u32,
}

#[derive(serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
struct WithOwnId {
    id: u64,
}

#[test]
fn with_id_flattens_the_key_next_to_the_fields_and_round_trips() {
    let value = WithId::new(
        7_u64,
        Form {
            title: "a".into(),
            qty: 2,
        },
    );
    let wire = serde_json::to_value(&value).unwrap();
    assert_eq!(wire, json!({ "id": 7, "title": "a", "qty": 2 }));
    let back: WithId<u64, Form> = serde_json::from_value(wire).unwrap();
    assert_eq!(back, value);
    let extra = json!({ "id": 7, "title": "a", "qty": 2, "other": 1 });
    assert!(serde_json::from_value::<WithId<u64, Form>>(extra).is_err());
    assert!(
        serde_json::from_value::<WithId<u64, Form>>(json!({ "title": "a", "qty": 2 })).is_err()
    );

    let id: Id<String> = serde_json::from_value(json!({ "id": "x-1" })).unwrap();
    assert_eq!(serde_json::to_value(&id).unwrap(), json!({ "id": "x-1" }));
    assert!(serde_json::from_value::<Id<u64>>(json!({ "id": 1, "title": "a" })).is_err());
}

#[test]
fn the_with_id_schema_holds_the_key_and_the_input_fields() {
    let document = schema_of::<WithId<u64, Form>>();
    let parts = document["schema"]["allOf"].as_array().expect("allOf");
    assert_eq!(parts[0]["required"], json!(["id"]));
    assert!(parts[0]["properties"]["id"].is_object());
    let form = &parts[1];
    let form = match form["$ref"].as_str() {
        Some(reference) => &document["components"][reference.rsplit('/').next().unwrap()],
        None => form,
    };
    assert!(
        form["properties"]["title"].is_object() && form["properties"]["qty"].is_object(),
        "{document}"
    );
}

fn sorted<'a>(names: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut names: Vec<&str> = names.collect();
    names.sort_unstable();
    names
}

#[test]
fn an_all_of_of_objects_merges_into_one_object_with_the_key_and_the_fields() {
    let set = normalize(&schema_of::<WithId<u64, Form>>()).unwrap();
    let merged = merge_all_of(&set.root, &set.types).expect("every part is an object");
    assert_eq!(merged["type"], "object");
    let properties = merged["properties"].as_object().unwrap();
    assert_eq!(
        sorted(properties.keys().map(String::as_str)),
        ["id", "qty", "title"]
    );
    let required = merged["required"].as_array().unwrap();
    assert_eq!(
        sorted(required.iter().filter_map(Value::as_str)),
        ["id", "qty", "title"]
    );
}

#[test]
fn merging_expands_references_and_leaves_every_other_shape_alone() {
    let id = json!({ "type": "object", "properties": { "id": { "type": "integer" } }, "required": ["id"] });
    let named = BTreeMap::from([(
        "Form".to_owned(),
        json!({ "type": "object", "description": "表单", "properties": { "title": { "type": "string" } }, "required": ["title"] }),
    )]);
    let by_reference = json!({ "allOf": [id, { "$ref": "#/components/schemas/Form" }] });
    assert_eq!(
        merge_all_of(&by_reference, &named),
        Some(json!({
            "type": "object",
            "description": "表单",
            "properties": { "id": { "type": "integer" }, "title": { "type": "string" } },
            "required": ["id", "title"],
        }))
    );
    let missing = json!({ "allOf": [id, { "$ref": "#/components/schemas/Gone" }] });
    let union = json!({ "allOf": [id, { "oneOf": [{ "type": "object", "properties": {} }] }] });
    let scalar = json!({ "allOf": [id, { "type": "string" }] });
    for schema in [&missing, &union, &scalar, &id] {
        assert_eq!(merge_all_of(schema, &named), None, "{schema}");
    }
}

fn object(field: &str, kind: &str) -> Value {
    json!({ "type": "object", "properties": { field: { "type": kind } }, "required": [field] })
}

#[test]
fn a_field_declared_twice_merges_only_when_both_schemas_agree() {
    let named = BTreeMap::new();
    let same = json!({ "allOf": [object("id", "integer"), object("id", "integer")] });
    assert_eq!(merge_all_of(&same, &named), Some(object("id", "integer")));
    let conflict = json!({ "allOf": [object("id", "integer"), object("id", "string")] });
    assert_eq!(merge_all_of(&conflict, &named), None);
}

#[test]
fn a_nested_all_of_merges_up_to_eight_levels_deep() {
    let named = BTreeMap::new();
    let nest = |levels: usize| {
        (0..levels).fold(
            object("title", "string"),
            |inner, _| json!({ "allOf": [inner] }),
        )
    };
    let shallow = json!({ "allOf": [object("id", "integer"), nest(3)] });
    let merged = merge_all_of(&shallow, &named).expect("three levels merge");
    let properties = merged["properties"].as_object().unwrap();
    assert_eq!(
        sorted(properties.keys().map(String::as_str)),
        ["id", "title"]
    );
    assert_eq!(
        merge_all_of(&nest(9), &named),
        Some(object("title", "string"))
    );
    assert_eq!(merge_all_of(&nest(10), &named), None);
}

#[test]
fn an_enum_member_is_not_merged() {
    let named = BTreeMap::new();
    let tagged = json!({ "type": "object", "properties": {}, "enum": [{}] });
    let strings = json!({ "type": "string", "enum": ["low", "high"] });
    for member in [tagged, strings] {
        let schema = json!({ "allOf": [object("id", "integer"), member] });
        assert_eq!(merge_all_of(&schema, &named), None, "{schema}");
    }
}

#[test]
fn id_and_list_input_project_the_documented_object_shapes() {
    let id = normalize(&schema_of::<Id<String>>()).unwrap();
    assert_eq!(id.root["type"], "object");
    assert_eq!(id.root["required"], json!(["id"]));
    assert_eq!(id.root["properties"]["id"]["type"], "string");

    let list = normalize(&schema_of::<ListInput>()).unwrap();
    let properties = list.root["properties"].as_object().expect("an object");
    assert_eq!(
        sorted(properties.keys().map(String::as_str)),
        [
            "after",
            "col_search",
            "filter_match",
            "filter_rules",
            "filters",
            "group",
            "page",
            "parent",
            "per_page",
            "search",
            "sort",
            "trashed"
        ]
    );
    assert_eq!(
        properties["filters"]["additionalProperties"]["$ref"],
        "#/components/schemas/FilterValue"
    );
    let variants = list.types["FilterValue"]["oneOf"].as_array().unwrap();
    let kinds: Vec<&str> = variants
        .iter()
        .filter_map(|variant| variant["type"].as_str())
        .collect();
    assert_eq!(kinds, ["boolean", "number", "string", "array"]);
    assert_eq!(variants[3]["items"]["type"], "string");
    assert!(list.types.contains_key("SortKey") && list.types.contains_key("SortDirection"));
}

fn descriptor(name: &'static str, source: &'static str) -> ProcedureDescriptor {
    ProcedureDescriptor {
        name,
        kind: ProcedureKind::Query,
        stream: false,
        bind: false,
        internal: false,
        public: false,
        position: Position::Local,
        description: "",
        source,
        input: schema_of::<()>,
        output: schema_of::<()>,
        fields: None,
        access: Access::NONE,
        layers: &[],
        idempotent: false,
        recent_auth: None,
        errors: &[],
        delivery: Delivery::Ordered,
        event: None,
        snapshot: None,
        http: None,
        governance: crate::procedure::ProcedureGovernance::DEFAULT,
    }
}

#[test]
fn a_name_declared_twice_fails_naming_both_places() {
    let first = descriptor("orders.list", "app::a::list");
    let second = descriptor("orders.list", "app::b::list");
    let error = check_names([&first, &second].into_iter()).unwrap_err();
    assert!(
        error.contains("app::a::list") && error.contains("app::b::list"),
        "{error}"
    );
    let other = descriptor("orders.show", "app::b::show");
    assert_eq!(check_names([&first, &other].into_iter()), Ok(()));
}

#[test]
fn a_bound_input_with_its_own_id_field_is_rejected() {
    let mut bound = descriptor("notes.rename", "app::rename");
    bound.fields = Some(schema_of::<WithOwnId>);
    assert!(
        check_bound_fields(&bound)
            .unwrap_err()
            .contains("must not declare an `id` field")
    );
    bound.fields = Some(schema_of::<Form>);
    assert_eq!(check_bound_fields(&bound), Ok(()));
}

#[test]
fn list_input_accepts_defaults_and_rejects_oversized_values() {
    let empty: ListInput = serde_json::from_value(json!({})).unwrap();
    assert_eq!(empty, ListInput::default());
    assert_eq!(empty.per_page_within(25), 25);
    let input: ListInput = serde_json::from_value(json!({
        "search": "a".repeat(257),
        "per_page": 500,
        "sort": [{ "column": "qty", "direction": "desc" }]
    }))
    .unwrap();
    let report = garde::Validate::validate(&input).unwrap_err();
    let fields: Vec<String> = report.iter().map(|(path, _)| path.to_string()).collect();
    assert_eq!(fields, ["search", "per_page"]);
    assert!(serde_json::from_value::<ListInput>(json!({ "unknown": 1 })).is_err());
}

#[test]
fn list_input_filter_rules_default_serialization_and_validation() {
    use crate::procedure::{
        FilterMatch, FilterOp, FilterRule, FilterValue, MAX_FILTER_IN_VALUES, MAX_FILTER_RULES,
        MAX_SEARCH_CHARS,
    };

    let wire = serde_json::to_value(ListInput::default()).unwrap();
    assert!(wire.get("filter_rules").is_none());
    assert!(wire.get("filter_match").is_none());

    let valid = ListInput {
        filter_rules: vec![
            FilterRule {
                field: "status".into(),
                op: FilterOp::Eq,
                value: Some(FilterValue::Text("open".into())),
                value_to: None,
            },
            FilterRule {
                field: "created_at".into(),
                op: FilterOp::Between,
                value: Some(FilterValue::Text("2026-01-01".into())),
                value_to: None,
            },
            FilterRule {
                field: "deleted_at".into(),
                op: FilterOp::IsNull,
                value: None,
                value_to: None,
            },
        ],
        filter_match: FilterMatch::Any,
        ..ListInput::default()
    };
    assert!(garde::Validate::validate(&valid).is_ok());

    let too_many_rules = ListInput {
        filter_rules: (0..=MAX_FILTER_RULES)
            .map(|i| FilterRule {
                field: format!("f{i}"),
                op: FilterOp::IsNotNull,
                value: None,
                value_to: None,
            })
            .collect(),
        ..ListInput::default()
    };
    let paths: Vec<String> = garde::Validate::validate(&too_many_rules)
        .unwrap_err()
        .iter()
        .map(|(p, _)| p.to_string())
        .collect();
    assert!(paths.iter().any(|p| p == "filter_rules"));

    let bad_rules = ListInput {
        filter_rules: vec![
            FilterRule {
                field: "   ".into(),
                op: FilterOp::Eq,
                value: Some(FilterValue::Text("a".repeat(MAX_SEARCH_CHARS + 1))),
                value_to: None,
            },
            FilterRule {
                field: "tags".into(),
                op: FilterOp::In,
                value: Some(FilterValue::Many(vec![
                    "x".into();
                    MAX_FILTER_IN_VALUES + 1
                ])),
                value_to: None,
            },
            FilterRule {
                field: "amount".into(),
                op: FilterOp::Between,
                value: None,
                value_to: None,
            },
            FilterRule {
                field: "deleted_at".into(),
                op: FilterOp::IsNull,
                value: Some(FilterValue::Bool(true)),
                value_to: Some(FilterValue::Bool(false)),
            },
        ],
        ..ListInput::default()
    };
    let err_paths: Vec<String> = garde::Validate::validate(&bad_rules)
        .unwrap_err()
        .iter()
        .map(|(p, _)| p.to_string())
        .collect();
    assert!(err_paths.contains(&"filter_rules[0].field".to_string()));
    assert!(err_paths.contains(&"filter_rules[0].value".to_string()));
    assert!(err_paths.contains(&"filter_rules[1].value".to_string()));
    assert!(err_paths.contains(&"filter_rules[2].value".to_string()));
    assert!(err_paths.contains(&"filter_rules[3].value".to_string()));
    assert!(err_paths.contains(&"filter_rules[3].value_to".to_string()));
}
