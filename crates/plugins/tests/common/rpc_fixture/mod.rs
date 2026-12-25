#[allow(dead_code)]
mod procedures {
    include!("../../../../runtime/tests/procedure/fixtures/procedures.rs");
}

use kxed_runtime::procedure::description::write_or_check;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

pub fn description() -> Value {
    let mut doc = kxed_runtime::procedure::document::describe(4, None);
    doc["procedures"].as_array_mut().unwrap().retain(|item| {
        item["name"].as_str().is_some_and(|name| {
            name.starts_with("orders.")
                || matches!(
                    name,
                    "create_order" | "internal_sweep" | "session.current" | "upload.begin"
                )
        })
    });
    if let Some(schemas) = doc.get("schemas").and_then(Value::as_object) {
        let mut refs = BTreeSet::new();
        let mut pending = vec![&doc["procedures"]];
        while let Some(item) = pending.pop() {
            match item {
                Value::Array(items) => pending.extend(items),
                Value::Object(fields) => {
                    pending.extend(fields.values());
                    if let Some(name) = fields
                        .get("$ref")
                        .and_then(Value::as_str)
                        .and_then(|target| target.strip_prefix("#/components/schemas/"))
                    {
                        if refs.insert(name.to_owned()) {
                            pending.extend(schemas.get(name));
                        }
                    }
                }
                _ => {}
            }
        }
        doc["schemas"]
            .as_object_mut()
            .unwrap()
            .retain(|name, _| refs.contains(name));
    }
    doc
}

pub fn assert_idempotency(
    generate: impl Fn(&Value) -> Result<String, String>,
    declaration: impl Fn(&str, &str, bool, bool) -> String,
) -> String {
    let unit = json!({ "root": { "type": "null" }, "types": {} });
    let mut doc = json!({
        "api_version": 1,
        "procedures": [
            { "name": "orders.get", "kind": "query", "stream": false, "idempotent": true, "input": unit, "output": unit },
            { "name": "orders.create", "kind": "mutation", "stream": false, "idempotent": false, "input": unit, "output": unit },
            { "name": "orders.put", "kind": "mutation", "stream": false, "idempotent": true, "input": unit, "output": unit },
        ],
    });
    let original = generate(&doc).unwrap();
    for flag in [None, Some(false), Some(true)] {
        for stream in [false, true] {
            let create = &mut doc["procedures"][1];
            create["stream"] = json!(stream);
            if let Some(value) = flag {
                create["idempotent"] = json!(value);
            } else {
                create.as_object_mut().unwrap().remove("idempotent");
            }
            let source = generate(&doc).unwrap();
            for expected in [
                declaration("orders.get", "query", false, true),
                declaration("orders.create", "mutation", stream, flag.unwrap_or(false)),
                declaration("orders.put", "mutation", false, true),
            ] {
                assert!(source.contains(&expected), "missing {expected} for {doc}");
            }
        }
    }
    let mut conflicting = doc["procedures"][2].clone();
    conflicting["idempotent"] = json!(false);
    doc["procedures"].as_array_mut().unwrap().push(conflicting);
    assert!(generate(&doc).unwrap_err().contains("orders.put"));
    original
}

pub fn assert_golden(source: &str, relative: &str, bless: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
    if std::env::var_os(bless).is_some() {
        std::fs::write(&path, source).unwrap();
    }
    assert!(
        std::fs::read_to_string(&path).unwrap() == source,
        "{} is stale; rerun with {bless}=1 and review the diff",
        path.display()
    );
}

pub fn assert_drift_detected(source: &str, file: &str, command: &str) {
    let directory = tempfile::tempdir().unwrap();
    let out = directory.path().join(file);
    assert!(
        !write_or_check(&out, source, false, command)
            .unwrap()
            .is_failed()
    );
    assert!(
        !write_or_check(&out, source, true, command)
            .unwrap()
            .is_failed()
    );
    let drifted = source.replace("API_VERSION = 4", "API_VERSION = 3");
    assert_ne!(drifted, source);
    std::fs::write(&out, &drifted).unwrap();
    assert!(
        write_or_check(&out, source, true, command)
            .unwrap()
            .is_failed(),
        "a drifted file fails --check"
    );
    assert_eq!(
        std::fs::read_to_string(&out).unwrap(),
        drifted,
        "--check never writes"
    );
}
