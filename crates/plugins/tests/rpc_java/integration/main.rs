//! 用 TS 生成器同一批样例 procedure 生成 Java 客户端，与 `tests/generated/KxedRpc.java` 逐字节比较；gate 的 `rpc-targets` 再用 `javac` 编译它并对真实 `/_rpc` 调用。描述有意变化时用 `KXED_TEST_RPC_JAVA_BLESS=1 cargo test -p kxed-plugins --features rpc-java --test rpc_java_integration` 重写。

#[allow(dead_code)]
mod procedures {
    include!("../../../../runtime/tests/procedure/fixtures/procedures.rs");
}

use kxed_plugins::rpc::codegen::java::generate;
use kxed_runtime::procedure::description::write_or_check;
use serde_json::{json, Value};
use std::path::PathBuf;

fn description() -> Value {
    let mut doc = kxed_runtime::procedure::document::describe(4, None);
    retain_fixture_procedures(&mut doc);
    doc
}

fn retain_fixture_procedures(doc: &mut Value) {
    let mut refs = std::collections::BTreeSet::new();
    if let Some(items) = doc.get_mut("procedures").and_then(Value::as_array_mut) {
        items.retain(|item| {
            item.get("name").and_then(Value::as_str).is_some_and(|n| {
                n.starts_with("orders.")
                    || matches!(
                        n,
                        "create_order" | "internal_sweep" | "session.current" | "upload.begin"
                    )
            })
        });
        for item in items.iter() {
            collect_refs(item, &mut refs);
        }
    }
    if let Some(schemas) = doc.get_mut("schemas").and_then(Value::as_object_mut) {
        loop {
            let before = refs.len();
            let current: Vec<String> = refs.iter().cloned().collect();
            for name in current {
                if let Some(schema) = schemas.get(&name) {
                    collect_refs(schema, &mut refs);
                }
            }
            if refs.len() == before {
                break;
            }
        }
        schemas.retain(|name, _| refs.contains(name));
    }
}

fn collect_refs(value: &Value, out: &mut std::collections::BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            if let Some(target) = map.get("$ref").and_then(Value::as_str) {
                if let Some(name) = target.strip_prefix("#/components/schemas/") {
                    out.insert(name.to_owned());
                }
            }
            for child in map.values() {
                collect_refs(child, out);
            }
        }
        Value::Array(items) => {
            for child in items {
                collect_refs(child, out);
            }
        }
        _ => {}
    }
}

fn source() -> String {
    generate(&description(), Some("dev.kxed.sample"), "KxedRpc").unwrap()
}

#[test]
fn the_generated_client_matches_the_committed_golden_file() {
    let source = source();
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/rpc_java/generated/KxedRpc.java");
    if std::env::var_os("KXED_TEST_RPC_JAVA_BLESS").is_some() {
        std::fs::write(&path, &source).unwrap();
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        committed == source,
        "{} is stale; rerun with KXED_TEST_RPC_JAVA_BLESS=1 and review the diff",
        path.display()
    );
}

#[test]
fn check_passes_on_the_generated_file_and_fails_once_it_drifts() {
    let source = source();
    let directory = std::env::temp_dir().join(format!("kxed-rpc-java-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let out = directory.join("KxedRpc.java");
    assert!(!write_or_check(&out, &source, false, "rpc java")
        .unwrap()
        .is_failed());
    assert!(!write_or_check(&out, &source, true, "rpc java")
        .unwrap()
        .is_failed());
    let drifted = source.replace("API_VERSION = 4", "API_VERSION = 3");
    std::fs::write(&out, &drifted).unwrap();
    assert!(
        write_or_check(&out, &source, true, "rpc java")
            .unwrap()
            .is_failed(),
        "a drifted file fails --check"
    );
    assert_eq!(
        std::fs::read_to_string(&out).unwrap(),
        drifted,
        "--check never writes"
    );
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn every_schema_shape_becomes_a_java_declaration() {
    let source = source();
    for expected in [
        "package dev.kxed.sample;",
        "public record CreateOrder(",
        "@JsonProperty(\"priority\") Priority priority",
        "public enum Priority {",
        "@JsonProperty(\"rush\") RUSH",
        "@JsonTypeInfo(use = JsonTypeInfo.Id.NAME, include = JsonTypeInfo.As.PROPERTY, property = \"status\")",
        "public sealed interface Status {",
        "record Shipped(",
        "record Pending() implements Status {}",
        "@JsonProperty(\"note\") Note note",
        "@JsonProperty(\"id\") long id",
        "public record orders_Order(",
        "public record billing_Order(",
        "public record OrdersListOutput(",
        "@JsonProperty(\"data\") List<orders_Order> data",
        "@JsonProperty(\"meta\") JsonNode meta",
        "public orders_Order ordersCreate(CreateOrder input)",
        "public billing_Order createOrder(CreateOrder input)",
        "public Flow.Publisher<Change> ordersFeed(Feed input)",
        "public SessionSnapshot sessionCurrent()",
        "public static final int API_VERSION = 4;",
    ] {
        assert!(
            source.contains(expected),
            "missing `{expected}` in:\n{source}"
        );
    }
    assert!(
        !source.contains("internalSweep"),
        "internal procedures stay out of the client"
    );
}

fn record<'a>(source: &'a str, header: &str) -> &'a str {
    let rest = source
        .split(header)
        .nth(1)
        .unwrap_or_else(|| panic!("missing `{header}` in:\n{source}"));
    rest.split(") {}").next().unwrap()
}

#[test]
fn id_and_with_id_inputs_are_strongly_typed_records() {
    let source = source();
    let get = record(&source, "public record OrdersGetInput(");
    assert!(get.contains("@JsonProperty(\"id\") long id"), "{get}");
    assert!(source.contains("public orders_Order ordersGet(OrdersGetInput input)"));

    let retitle = record(&source, "public record OrdersRetitleInput(");
    for expected in [
        "@JsonProperty(\"id\") long id",
        "@JsonProperty(\"title\") String title",
        "@JsonProperty(\"priority\") Priority priority",
    ] {
        assert!(
            retitle.contains(expected),
            "missing `{expected}` in {retitle}"
        );
    }
    assert!(source.contains("public void ordersRetitle(OrdersRetitleInput input)"));
}

#[test]
fn list_input_keeps_its_columns_and_reads_the_untagged_filter_value_as_json() {
    let source = source();
    let list = record(&source, "public record ListInput(");
    for expected in [
        "@JsonProperty(\"filters\") Map<String, JsonNode> filters",
        "@JsonProperty(\"sort\") List<SortKey> sort",
        "@JsonProperty(\"col_search\")",
        "@JsonProperty(\"search\") String search",
    ] {
        assert!(list.contains(expected), "missing `{expected}` in {list}");
    }
    assert!(record(&source, "public record SortKey(")
        .contains("@JsonProperty(\"column\") String column"));
    assert!(source.contains("public enum SortDirection {"));
    assert!(source.contains("public OrdersSearchOutput ordersSearch(ListInput input)"));
}

fn with_input(root: Value, types: Value) -> Value {
    json!({
        "api_version": 1,
        "procedures": [{ "name": "orders.retitle", "kind": "mutation", "stream": false,
            "input": { "root": root, "types": types },
            "output": { "root": { "type": "null" }, "types": {} } }],
    })
}

#[test]
fn an_all_of_merges_referenced_object_parts_and_other_parts_stay_json() {
    let id = json!({ "type": "object", "properties": { "id": { "type": "integer", "format": "int64" } }, "required": ["id"] });
    let form = json!({ "type": "object", "properties": { "title": { "type": "string" } }, "required": ["title"] });
    let referenced = with_input(
        json!({ "allOf": [id, { "$ref": "#/components/schemas/Form" }] }),
        json!({ "Form": form }),
    );
    let source = generate(&referenced, None, "KxedRpc").unwrap();
    let merged = record(&source, "public record OrdersRetitleInput(");
    assert!(
        merged.contains("@JsonProperty(\"id\") long id")
            && merged.contains("@JsonProperty(\"title\") String title")
    );
    assert!(source.contains("public void ordersRetitle(OrdersRetitleInput input)"));

    let nested = with_input(
        json!({ "allOf": [id, { "allOf": [{ "$ref": "#/components/schemas/Form" }] }] }),
        json!({ "Form": form }),
    );
    let source = generate(&nested, None, "KxedRpc").unwrap();
    let merged = record(&source, "public record OrdersRetitleInput(");
    assert!(
        merged.contains("long id") && merged.contains("String title"),
        "{merged}"
    );

    let conflict = json!({ "type": "object", "properties": { "id": { "type": "string" } }, "required": ["id"] });
    let tagged = json!({ "type": "string", "enum": ["low", "high"] });
    for other in [json!({ "type": "string" }), conflict, tagged] {
        let weak = with_input(json!({ "allOf": [id, other] }), json!({}));
        let source = generate(&weak, None, "KxedRpc").unwrap();
        assert!(
            source.contains("public void ordersRetitle(JsonNode input)"),
            "{source}"
        );
    }
}

#[test]
fn names_that_java_cannot_hold_are_refused() {
    assert!(generate(&description(), None, "kxed-rpc")
        .unwrap_err()
        .contains("class name"));
    assert!(generate(&description(), Some("dev.1x"), "KxedRpc")
        .unwrap_err()
        .contains("package"));
    let document = json!({
        "api_version": 1,
        "procedures": [
            { "name": "orders.create", "kind": "mutation", "stream": false, "input": { "root": { "type": "null" }, "types": {} }, "output": { "root": { "type": "null" }, "types": {} } },
            { "name": "orders_create", "kind": "mutation", "stream": false, "input": { "root": { "type": "null" }, "types": {} }, "output": { "root": { "type": "null" }, "types": {} } },
        ],
    });
    assert!(generate(&document, None, "KxedRpc")
        .unwrap_err()
        .contains("both become the Java method"));
    let clash = json!({
        "api_version": 1,
        "procedures": [{ "name": "probe", "kind": "query", "stream": false,
            "input": { "root": { "type": "null" }, "types": {} },
            "output": { "root": { "$ref": "#/components/schemas/HttpTransport" }, "types": { "HttpTransport": { "type": "object", "properties": { "a": { "type": "string" } } } } } }],
    });
    assert!(generate(&clash, None, "KxedRpc")
        .unwrap_err()
        .contains("clashes"));
}

#[test]
fn metadata_exposes_idempotent_and_methods_provide_call_options_overloads() {
    let unit = json!({ "root": { "type": "null" }, "types": {} });
    let doc = json!({
        "api_version": 1,
        "procedures": [
            { "name": "orders.get", "kind": "query", "stream": false, "idempotent": true, "input": unit, "output": unit },
            { "name": "orders.create", "kind": "mutation", "stream": false, "idempotent": false, "input": unit, "output": unit },
            { "name": "orders.put", "kind": "mutation", "stream": false, "idempotent": true, "input": unit, "output": unit },
        ],
    });
    let source = generate(&doc, None, "KxedRpc").unwrap();
    for expected in [
        "public record ProcedureInfo(String kind, boolean stream, boolean idempotent) {}",
        "public record CallOptions(Map<String, String> headers)",
        "withHeader(\"Idempotency-Key\", key)",
        "withHeader(\"X-Password-Confirmation\", token)",
        "procedures.put(\"orders.get\", new ProcedureInfo(\"query\", false, true));",
        "procedures.put(\"orders.create\", new ProcedureInfo(\"mutation\", false, false));",
        "procedures.put(\"orders.put\", new ProcedureInfo(\"mutation\", false, true));",
        "public void ordersCreate()",
        "public void ordersCreate(CallOptions options)",
    ] {
        assert!(
            source.contains(expected),
            "missing `{expected}` in:\n{source}"
        );
    }
    let full = source_with_fixtures();
    assert!(full.contains("public orders_Order ordersCreate(CreateOrder input)"));
    assert!(
        full.contains("public orders_Order ordersCreate(CreateOrder input, CallOptions options)")
    );
    assert!(
        full.contains("public Flow.Publisher<Change> ordersFeed(Feed input, CallOptions options)")
    );
}

fn source_with_fixtures() -> String {
    source()
}
