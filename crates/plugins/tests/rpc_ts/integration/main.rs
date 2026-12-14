//! 用真实 procedure 与 utoipa 派生的类型生成 kxed-rpc.ts，与 `client/tests/generated/kxed-rpc.ts` 逐字节比较。
//! 那份文件同时是 TS 侧的消费者：`vp check` 按 strict 类型检查它，`vp test` 用假传输调用它。
//! 描述有意变化时用 `KXED_TEST_RPC_TS_BLESS=1 cargo test -p kxed-plugins --features rpc-ts --test rpc_ts_integration` 重写。

/// TS、Java、PHP 生成器的 golden 共用同一批样例 procedure。
#[allow(dead_code)]
mod procedures {
    include!("../../../../runtime/tests/procedure/fixtures/procedures.rs");
}

use kxed_plugins::rpc::codegen::ts::{
    generate, generate_with, RpcInt64Mode, RpcTarget, RpcTsOptions,
};
use kxed_runtime::procedure::description::write_or_check;
use serde_json::{json, Value};
use std::path::PathBuf;

fn golden_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("assets/rpc-ts/client/tests/generated/kxed-rpc.ts")
}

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

#[test]
fn the_generated_client_matches_the_committed_golden_file() {
    let source = generate(&description(), None, RpcTarget::Web).unwrap();
    let path = golden_path();
    if std::env::var_os("KXED_TEST_RPC_TS_BLESS").is_some() {
        std::fs::write(&path, &source).unwrap();
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        committed == source,
        "{} is stale; rerun with KXED_TEST_RPC_TS_BLESS=1 and review the diff",
        path.display()
    );
}

#[test]
fn check_passes_on_the_golden_file_and_fails_once_it_drifts() {
    let source = generate(&description(), None, RpcTarget::Web).unwrap();
    let directory = std::env::temp_dir().join(format!("kxed-rpc-ts-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let out = directory.join("kxed-rpc.ts");
    assert!(!write_or_check(&out, &source, false, "rpc ts")
        .unwrap()
        .is_failed());
    assert!(!write_or_check(&out, &source, true, "rpc ts")
        .unwrap()
        .is_failed());
    std::fs::write(&out, source.replace("API_VERSION = 4", "API_VERSION = 3")).unwrap();
    assert!(
        write_or_check(&out, &source, true, "rpc ts")
            .unwrap()
            .is_failed(),
        "a drifted file fails --check"
    );
    assert_eq!(
        std::fs::read_to_string(&out).unwrap(),
        source.replace("API_VERSION = 4", "API_VERSION = 3"),
        "--check never writes"
    );
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn every_utoipa_shape_reaches_the_generated_types() {
    let source = generate(&description(), None, RpcTarget::Web).unwrap();
    for expected in [
        "note?: Note | null",
        "title?: string | null",
        "export type orders_Order = {",
        "export type billing_Order = {",
        "status: \"pending\"",
        "status: \"shipped\"",
        "int64：超过 2^53 的值在 JS 里会丢精度",
        "create(input: CreateOrder, options?: CallOptions): Promise<orders_Order>",
        "createOrder(input: CreateOrder, options?: CallOptions): Promise<billing_Order>",
        "feed(input: Feed, options?: CallOptions): AsyncIterable<Change>",
        "list(input?: null, options?: CallOptions): Promise<{",
        "data: Array<orders_Order>",
        "export const API_VERSION = 4",
    ] {
        assert!(
            source.contains(expected),
            "missing `{expected}` in:\n{source}"
        );
    }
    assert!(
        !source.contains("internal_sweep"),
        "internal procedures stay out of the client"
    );
}

#[test]
fn id_with_id_and_list_input_reach_the_generated_types() {
    let source = generate(&description(), None, RpcTarget::Web).unwrap();
    let method = |name: &str| {
        let start = source
            .find(&format!("  {name}(input: "))
            .unwrap_or_else(|| panic!("missing `{name}` in:\n{source}"));
        source[start..]
            .split("): Promise")
            .next()
            .unwrap()
            .to_owned()
    };
    let get = method("get");
    assert!(get.contains("id: number"), "{get}");
    assert!(!get.contains(" & "), "an Id is one object: {get}");
    let retitle = method("retitle");
    assert!(
        retitle.contains("id: number") && retitle.contains(" & "),
        "WithId is the key object intersected with the form: {retitle}"
    );
    assert!(
        retitle.contains("title: string") || retitle.contains("& Retitle"),
        "{retitle}"
    );
    assert!(source.contains("search(input: ListInput, options?: CallOptions): Promise<{"));
    assert!(source.contains("export type ListInput = {"));
    assert!(source.contains("filters?: Record<string, FilterValue>"));
    assert!(source.contains("export type FilterValue = boolean | number | string | Array<string>"));
    assert!(source.contains("sort?: Array<SortKey>"));
}

#[test]
fn the_desktop_target_adds_procedures_that_only_the_desktop_binary_has() {
    let desktop = json!({
        "api_version": 4,
        "procedures": [{
            "name": "fs.read_text", "kind": "query", "stream": false, "description": "读本机文件",
            "input": { "root": { "type": "object", "properties": { "path": { "type": "string" } }, "required": ["path"] }, "types": {} },
            "output": { "root": { "type": "string" }, "types": {} },
        }],
    });
    let web = generate(&description(), None, RpcTarget::Web).unwrap();
    assert!(!web.contains("readText"));
    let both = generate(&description(), Some(&desktop), RpcTarget::Desktop).unwrap();
    assert!(both.contains("readText(input: {"), "{both}");
    assert!(
        generate(&description(), Some(&desktop), RpcTarget::Web).is_err(),
        "web does not read a desktop description"
    );
}

#[test]
fn a_procedure_name_that_cannot_round_trip_is_refused() {
    let document = json!({
        "api_version": 1,
        "procedures": [{ "name": "orders.Create", "kind": "query", "stream": false, "input": { "root": { "type": "null" }, "types": {} }, "output": { "root": { "type": "null" }, "types": {} } }],
    });
    let error = generate(&document, None, RpcTarget::Web).unwrap_err();
    assert!(error.contains("camelCase round trip"), "{error}");
}

#[test]
fn a_type_that_collides_with_the_runtime_is_refused() {
    let document = json!({
        "api_version": 1,
        "procedures": [{ "name": "probe", "kind": "query", "stream": false,
            "input": { "root": { "type": "null" }, "types": {} },
            "output": { "root": { "$ref": "#/components/schemas/RpcError" }, "types": { "RpcError": { "type": "object" } } } }],
    });
    let error = generate(&document, None, RpcTarget::Web).unwrap_err();
    assert!(error.contains("clashes"), "{error}");
}

#[test]
fn int64_string_mode_maps_64_bit_integers_to_string_and_omits_precision_warning() {
    let options = RpcTsOptions::new().with_int64(RpcInt64Mode::String);
    let source = generate_with(&description(), None, options).unwrap();
    assert!(source.contains("target web，int64 string"), "{source}");
    assert!(
        !source.contains("int64：超过 2^53 的值在 JS 里会丢精度"),
        "string mode should not emit the JS number precision warning"
    );
    assert!(source.contains("id: string"), "{source}");
    assert!(source.contains("qty: number"), "{source}");
}

#[test]
fn int128_and_uint128_fields_always_map_to_string_in_generated_client() {
    let document = json!({
        "api_version": 1,
        "procedures": [{
            "name": "ledger.snapshot",
            "kind": "query",
            "stream": false,
            "input": {
                "root": {
                    "type": "object",
                    "properties": {
                        "trace_id": { "type": "integer", "format": "uint128" },
                        "delta": { "type": ["integer", "null"], "format": "int128" },
                        "account_id": { "type": "integer", "format": "int64" },
                        "count": { "type": "integer", "format": "int32" }
                    },
                    "required": ["trace_id", "account_id", "count"]
                },
                "types": {}
            },
            "output": {
                "root": { "type": "array", "items": { "type": "integer", "format": "uint128" } },
                "types": {}
            }
        }],
    });
    let default_source = generate(&document, None, RpcTarget::Web).unwrap();
    assert!(
        default_source.contains("trace_id: string"),
        "{default_source}"
    );
    assert!(
        default_source.contains("delta?: string | null"),
        "{default_source}"
    );
    assert!(
        default_source.contains("account_id: number"),
        "{default_source}"
    );
    assert!(default_source.contains("count: number"), "{default_source}");
    assert!(
        default_source.contains("Promise<Array<string>>"),
        "{default_source}"
    );

    let string_source = generate_with(
        &document,
        None,
        RpcTsOptions::new().with_int64(RpcInt64Mode::String),
    )
    .unwrap();
    assert!(
        string_source.contains("trace_id: string"),
        "{string_source}"
    );
    assert!(
        string_source.contains("account_id: string"),
        "{string_source}"
    );
    assert!(string_source.contains("count: number"), "{string_source}");
}

#[test]
fn multi_target_codegen_binds_default_transports_and_optional_local_describe() {
    let local = json!({
        "api_version": 4,
        "procedures": [{
            "name": "device.info", "kind": "query", "stream": false, "description": "本机设备信息",
            "input": { "root": { "type": "null" }, "types": {} },
            "output": { "root": { "type": "string" }, "types": {} },
        }],
    });

    for (target, expected_transport) in [
        (RpcTarget::Desktop, "tauriTransport()"),
        (RpcTarget::Tauri, "tauriTransport()"),
        (RpcTarget::Capacitor, "capacitorTransport()"),
        (RpcTarget::Webview, "webviewTransport()"),
        (RpcTarget::Nsh, "nshTransport()"),
    ] {
        let parsed: RpcTarget = target.as_str().parse().unwrap();
        assert_eq!(parsed, target);

        let merged = generate(&description(), Some(&local), target).unwrap();
        assert!(merged.contains("device:"), "{merged}");
        assert!(merged.contains("info("), "{merged}");
        assert!(
            merged.contains(expected_transport),
            "target `{}` missing default transport `{expected_transport}`",
            target.as_str()
        );
        assert!(
            merged.contains("export function hybridTransport("),
            "all targets embed hybridTransport"
        );
        assert!(
            !merged.contains("from 'nsh'"),
            "default target `{}` must remain dependency-free",
            target.as_str()
        );
    }

    let nsh_with_signals = generate_with(
        &description(),
        None,
        RpcTsOptions::new()
            .with_target(RpcTarget::Nsh)
            .with_nsh_signals(true),
    )
    .unwrap();
    assert!(nsh_with_signals.contains("import { signal } from 'nsh'"));
    assert!(nsh_with_signals.contains("export function createNshRpcQuery<T>"));

    let invalid_signals = generate_with(
        &description(),
        None,
        RpcTsOptions::new()
            .with_target(RpcTarget::Web)
            .with_nsh_signals(true),
    )
    .unwrap_err();
    assert!(invalid_signals.contains("--nsh-signals"));
}

#[test]
fn procedures_metadata_preserves_idempotent_flag() {
    let unit = json!({ "root": { "type": "null" }, "types": {} });
    let doc = json!({
        "api_version": 1,
        "procedures": [
            { "name": "orders.get", "kind": "query", "stream": false, "idempotent": true, "input": unit, "output": unit },
            { "name": "orders.create", "kind": "mutation", "stream": false, "idempotent": false, "input": unit, "output": unit },
            { "name": "orders.put", "kind": "mutation", "stream": false, "idempotent": true, "input": unit, "output": unit },
        ],
    });
    let source = generate(&doc, None, RpcTarget::Web).unwrap();
    for expected in [
        "export const PROCEDURES: Readonly<Record<string, ProcedureInfo>> = {",
        "\"orders.get\": { kind: 'query', stream: false, idempotent: true }",
        "\"orders.create\": { kind: 'mutation', stream: false, idempotent: false }",
        "\"orders.put\": { kind: 'mutation', stream: false, idempotent: true }",
    ] {
        assert!(
            source.contains(expected),
            "missing `{expected}` in:\n{source}"
        );
    }
}

#[test]
fn all_targets_emit_zero_relative_imports_and_protect_submodule_export_names() {
    for target in [
        RpcTarget::Web,
        RpcTarget::Desktop,
        RpcTarget::Tauri,
        RpcTarget::Capacitor,
        RpcTarget::Webview,
        RpcTarget::Nsh,
    ] {
        let source = generate(&description(), None, target).unwrap();
        assert!(
            !source.contains("from './"),
            "target `{}` leaked relative import",
            target.as_str()
        );
        assert!(
            !source.contains("kxed:reexports"),
            "target `{}` leaked reexport marker",
            target.as_str()
        );
    }

    for reserved in [
        "HybridTransport",
        "WebviewIpcBridge",
        "WsOptions",
        "SubAppBridge",
    ] {
        let doc = json!({
            "api_version": 1,
            "procedures": [{ "name": "probe", "kind": "query", "stream": false,
                "input": { "root": { "type": "null" }, "types": {} },
                "output": { "root": { "$ref": format!("#/components/schemas/{reserved}") }, "types": { reserved: { "type": "object" } } } }],
        });
        let err = generate(&doc, None, RpcTarget::Web).unwrap_err();
        assert!(err.contains("clashes"), "{reserved}: {err}");
    }
}
