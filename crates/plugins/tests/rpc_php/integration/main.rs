//! 用各生成器共用的样例 procedure 生成 PHP 客户端，与 `tests/rpc_php/generated/KxedRpc.php` 逐字节比较；gate 的 `rpc-targets` 再用 `php -l` 检查它并对真实 `/_rpc` 调用。描述有意变化时用 `KXED_TEST_RPC_PHP_BLESS=1 cargo test --locked -p kxed-plugins --features rpc-php --test rpc_php_integration` 重写。

#[path = "../../common/rpc_fixture/mod.rs"]
mod rpc_fixture;

use kxed_plugins::rpc::codegen::php::generate;
use rpc_fixture::description;
use serde_json::{Value, json};

fn source() -> String {
    generate(&description(), Some("Kxed\\Sample"), "KxedRpc").unwrap()
}

#[test]
fn the_generated_client_matches_the_committed_golden_file() {
    rpc_fixture::assert_golden(
        &source(),
        "tests/rpc_php/generated/KxedRpc.php",
        "KXED_TEST_RPC_PHP_BLESS",
    );
}

#[test]
fn check_passes_on_the_generated_file_and_fails_once_it_drifts() {
    rpc_fixture::assert_drift_detected(&source(), "KxedRpc.php", "rpc php");
}

#[test]
fn every_schema_shape_becomes_a_php_declaration() {
    let source = source();
    for expected in [
        "namespace Kxed\\Sample;",
        "declare(strict_types=1);",
        "final class CreateOrder\n",
        "public readonly ?Priority $priority = null,",
        "priority: ($data['priority'] ?? null) === null ? null : Priority::from(($data['priority'] ?? null)),",
        "enum Priority: string\n",
        "case RUSH = 'rush';",
        "abstract class Status\n",
        "final class StatusShipped extends Status\n",
        "'pending' => StatusPending::fromArray($data),",
        "'status' => 'shipped',",
        "public readonly int $id,",
        "final class orders_Order\n",
        "final class billing_Order\n",
        "/** @var list<orders_Order> */",
        "data: array_map(static fn ($v) => orders_Order::fromArray($v), $data['data']),",
        "public function ordersCreate(CreateOrder $input, array $headers = []): orders_Order",
        "public function createOrder(CreateOrder $input, array $headers = []): billing_Order",
        "@return \\Generator<int, Change>",
        "public function ordersFeed(Feed $input, array $headers = []): \\Generator",
        "yield Change::fromArray($item);",
        "public function sessionCurrent(array $headers = []): SessionSnapshot",
        "public const API_VERSION = 4;",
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

fn class<'a>(source: &'a str, header: &str) -> &'a str {
    let rest = source
        .split(header)
        .nth(1)
        .unwrap_or_else(|| panic!("missing `{header}` in:\n{source}"));
    rest.split("\n}\n").next().unwrap()
}

#[test]
fn id_and_with_id_inputs_are_strongly_typed_classes() {
    let source = source();
    let get = class(&source, "final class OrdersGetInput\n");
    assert!(get.contains("public readonly int $id,"), "{get}");
    assert!(source.contains(
        "public function ordersGet(OrdersGetInput $input, array $headers = []): orders_Order"
    ));

    let retitle = class(&source, "final class OrdersRetitleInput\n");
    for expected in [
        "public readonly int $id,",
        "public readonly string $title,",
        "public readonly ?Priority $priority = null,",
        "'id' => $this->id,",
        "'title' => $this->title,",
    ] {
        assert!(
            retitle.contains(expected),
            "missing `{expected}` in {retitle}"
        );
    }
    assert!(source.contains(
        "public function ordersRetitle(OrdersRetitleInput $input, array $headers = []): void"
    ));
}

#[test]
fn list_input_keeps_its_columns_and_reads_the_untagged_filter_value_as_mixed() {
    let source = source();
    let list = class(&source, "final class ListInput\n");
    for expected in [
        "public readonly ?array $filters = null,",
        "/** @var array<string, mixed>|null */",
        "public readonly ?array $sort = null,",
        "public readonly ?string $search = null,",
        "public readonly ?array $colSearch = null,",
    ] {
        assert!(list.contains(expected), "missing `{expected}` in {list}");
    }
    assert!(source.contains("final class SortKey\n"));
    assert!(source.contains("enum SortDirection: string\n"));
    assert!(source.contains(
        "public function ordersSearch(ListInput $input, array $headers = []): OrdersSearchOutput"
    ));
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
fn an_all_of_merges_referenced_object_parts_and_other_parts_stay_mixed() {
    let id = json!({ "type": "object", "properties": { "id": { "type": "integer", "format": "int64" } }, "required": ["id"] });
    let form = json!({ "type": "object", "properties": { "title": { "type": "string" } }, "required": ["title"] });
    let referenced = with_input(
        json!({ "allOf": [id, { "$ref": "#/components/schemas/Form" }] }),
        json!({ "Form": form }),
    );
    let source = generate(&referenced, None, "KxedRpc").unwrap();
    let merged = class(&source, "final class OrdersRetitleInput\n");
    assert!(
        merged.contains("public readonly int $id,")
            && merged.contains("public readonly string $title,")
    );
    assert!(source.contains(
        "public function ordersRetitle(OrdersRetitleInput $input, array $headers = []): void"
    ));

    let nested = with_input(
        json!({ "allOf": [id, { "allOf": [{ "$ref": "#/components/schemas/Form" }] }] }),
        json!({ "Form": form }),
    );
    let source = generate(&nested, None, "KxedRpc").unwrap();
    let merged = class(&source, "final class OrdersRetitleInput\n");
    assert!(
        merged.contains("int $id,") && merged.contains("string $title,"),
        "{merged}"
    );

    let conflict = json!({ "type": "object", "properties": { "id": { "type": "string" } }, "required": ["id"] });
    let tagged = json!({ "type": "string", "enum": ["low", "high"] });
    for other in [json!({ "type": "string" }), conflict, tagged] {
        let weak = with_input(json!({ "allOf": [id, other] }), json!({}));
        let source = generate(&weak, None, "KxedRpc").unwrap();
        assert!(
            source
                .contains("public function ordersRetitle(mixed $input, array $headers = []): void"),
            "{source}"
        );
    }
}

fn probe(types: Value, root: Value) -> Value {
    json!({
        "api_version": 1,
        "procedures": [{ "name": "probe", "kind": "query", "stream": false,
            "input": { "root": { "type": "null" }, "types": {} },
            "output": { "root": root, "types": types } }],
    })
}

#[test]
fn names_that_php_cannot_hold_are_refused() {
    assert!(
        generate(&description(), None, "kxed-rpc")
            .unwrap_err()
            .contains("class name")
    );
    assert!(
        generate(&description(), Some("Kxed\\1x"), "KxedRpc")
            .unwrap_err()
            .contains("namespace")
    );
    let unit = json!({ "root": { "type": "null" }, "types": {} });
    let document = json!({
        "api_version": 1,
        "procedures": [
            { "name": "orders.create", "kind": "mutation", "stream": false, "input": unit, "output": unit },
            { "name": "orders_create", "kind": "mutation", "stream": false, "input": unit, "output": unit },
        ],
    });
    assert!(
        generate(&document, None, "KxedRpc")
            .unwrap_err()
            .contains("both become the PHP method")
    );
    let object = json!({ "type": "object", "properties": { "a": { "type": "string" } } });
    let reserved = probe(
        json!({ "List": object }),
        json!({ "$ref": "#/components/schemas/List" }),
    );
    assert!(
        generate(&reserved, None, "KxedRpc")
            .unwrap_err()
            .contains("reserved word")
    );
    let client = probe(
        json!({ "kxedrpc": object }),
        json!({ "$ref": "#/components/schemas/kxedrpc" }),
    );
    assert!(
        generate(&client, None, "KxedRpc")
            .unwrap_err()
            .contains("clashes")
    );
    let cased = probe(
        json!({ "Order": object, "order": object }),
        json!({ "type": "array", "items": { "$ref": "#/components/schemas/Order" } }),
    );
    assert!(
        generate(&cased, None, "KxedRpc")
            .unwrap_err()
            .contains("differ only in case")
    );
}

#[test]
fn metadata_exposes_idempotent_and_methods_forward_per_call_headers() {
    let source = rpc_fixture::assert_idempotency(
        |doc| generate(doc, None, "KxedRpc"),
        |name, kind, stream, flag| {
            format!(
                "'{name}' => ['kind' => '{kind}', 'stream' => {stream}, 'idempotent' => {flag}],"
            )
        },
    );
    for expected in [
        "public const PROCEDURES = [",
        "foreach ($headers as $headerName => $headerValue)",
        "public function ordersCreate(array $headers = []): void",
        "$this->call('orders.create', null, $headers);",
    ] {
        assert!(
            source.contains(expected),
            "missing `{expected}` in:\n{source}"
        );
    }
}
