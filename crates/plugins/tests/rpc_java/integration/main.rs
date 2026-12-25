//! 用 TS 生成器同一批样例 procedure 生成 Java 客户端，与 `tests/rpc_java/generated/KxedRpc.java` 逐字节比较；gate 的 `rpc-targets` 再用 `javac` 编译它并对真实 `/_rpc` 调用。描述有意变化时用 `KXED_TEST_RPC_JAVA_BLESS=1 cargo test --locked -p kxed-plugins --features rpc-java --test rpc_java_integration` 重写。

#[path = "../../common/rpc_fixture/mod.rs"]
mod rpc_fixture;

use kxed_plugins::rpc::codegen::java::generate;
use rpc_fixture::description;
use serde_json::{Value, json};

fn source() -> String {
    generate(&description(), Some("dev.kxed.sample"), "KxedRpc").unwrap()
}

#[test]
fn the_generated_client_matches_the_committed_golden_file() {
    rpc_fixture::assert_golden(
        &source(),
        "tests/rpc_java/generated/KxedRpc.java",
        "KXED_TEST_RPC_JAVA_BLESS",
    );
}

#[test]
fn check_passes_on_the_generated_file_and_fails_once_it_drifts() {
    rpc_fixture::assert_drift_detected(&source(), "KxedRpc.java", "rpc java");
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
    assert!(
        record(&source, "public record SortKey(")
            .contains("@JsonProperty(\"column\") String column")
    );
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
    assert!(
        generate(&description(), None, "kxed-rpc")
            .unwrap_err()
            .contains("class name")
    );
    assert!(
        generate(&description(), Some("dev.1x"), "KxedRpc")
            .unwrap_err()
            .contains("package")
    );
    let document = json!({
        "api_version": 1,
        "procedures": [
            { "name": "orders.create", "kind": "mutation", "stream": false, "input": { "root": { "type": "null" }, "types": {} }, "output": { "root": { "type": "null" }, "types": {} } },
            { "name": "orders_create", "kind": "mutation", "stream": false, "input": { "root": { "type": "null" }, "types": {} }, "output": { "root": { "type": "null" }, "types": {} } },
        ],
    });
    assert!(
        generate(&document, None, "KxedRpc")
            .unwrap_err()
            .contains("both become the Java method")
    );
    let clash = json!({
        "api_version": 1,
        "procedures": [{ "name": "probe", "kind": "query", "stream": false,
            "input": { "root": { "type": "null" }, "types": {} },
            "output": { "root": { "$ref": "#/components/schemas/HttpTransport" }, "types": { "HttpTransport": { "type": "object", "properties": { "a": { "type": "string" } } } } } }],
    });
    assert!(
        generate(&clash, None, "KxedRpc")
            .unwrap_err()
            .contains("clashes")
    );
}

#[test]
fn metadata_exposes_idempotent_and_methods_provide_call_options_overloads() {
    let source = rpc_fixture::assert_idempotency(
        |doc| generate(doc, None, "KxedRpc"),
        |name, kind, stream, flag| {
            format!("procedures.put(\"{name}\", new ProcedureInfo(\"{kind}\", {stream}, {flag}));")
        },
    );
    for expected in [
        "public record ProcedureInfo(String kind, boolean stream, boolean idempotent) {}",
        "public record CallOptions(Map<String, String> headers)",
        "withHeader(\"Idempotency-Key\", key)",
        "withHeader(\"X-Password-Confirmation\", token)",
        "public void ordersCreate()",
        "public void ordersCreate(CallOptions options)",
    ] {
        assert!(
            source.contains(expected),
            "missing `{expected}` in:\n{source}"
        );
    }
    let full = self::source();
    assert!(full.contains("public orders_Order ordersCreate(CreateOrder input)"));
    assert!(
        full.contains("public orders_Order ordersCreate(CreateOrder input, CallOptions options)")
    );
    assert!(
        full.contains("public Flow.Publisher<Change> ordersFeed(Feed input, CallOptions options)")
    );
}
