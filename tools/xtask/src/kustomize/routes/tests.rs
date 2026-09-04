use super::validate_ingress;
use serde_json::{json, Value as JsonValue};
use serde_yaml_ng::Value;

fn document(value: JsonValue) -> Value {
    serde_yaml_ng::to_value(value).unwrap()
}

fn public_paths() -> Vec<JsonValue> {
    [
        ("/", "Exact"),
        ("/audit", "Exact"),
        ("/broadcast", "Prefix"),
        ("/compute", "Exact"),
        ("/healthz", "Exact"),
        ("/jobs", "Prefix"),
        ("/plugins", "Exact"),
        ("/push", "Prefix"),
        ("/readyz", "Exact"),
        ("/ws", "Exact"),
    ]
    .into_iter()
    .map(|(path, path_type)| {
        json!({
            "path": path,
            "pathType": path_type,
            "backend": {"service": {"name": "kxed-http", "port": {"number": 8080}}}
        })
    })
    .collect()
}

fn valid_documents() -> Vec<Value> {
    vec![
        document(json!({
            "apiVersion": "networking.k8s.io/v1",
            "kind": "Ingress",
            "metadata": {"name": "kxed-http"},
            "spec": {
                "ingressClassName": "nginx",
                "rules": [{"http": {"paths": public_paths()}}]
            }
        })),
        load_balancer("kxed-tcp"),
        load_balancer("kxed-udp"),
    ]
}

fn load_balancer(name: &str) -> Value {
    document(json!({
        "apiVersion": "v1",
        "kind": "Service",
        "metadata": {"name": name},
        "spec": {"type": "LoadBalancer"}
    }))
}

#[test]
fn accepts_the_complete_public_ingress_surface() {
    validate_ingress(&valid_documents()).unwrap();
}

#[test]
fn rejects_a_second_host_rule() {
    let mut documents = valid_documents();
    let rules = documents[0]["spec"]["rules"].as_sequence_mut().unwrap();
    rules.push(document(
        json!({"host": "unexpected.example", "http": {"paths": []}}),
    ));
    let error = validate_ingress(&documents).unwrap_err();
    assert!(error.to_string().contains("one hostless rule"));
}

#[test]
fn rejects_a_default_backend() {
    let mut documents = valid_documents();
    documents[0]["spec"]["defaultBackend"] = document(json!({
        "service": {"name": "unexpected", "port": {"number": 8080}}
    }));
    let error = validate_ingress(&documents).unwrap_err();
    assert!(error.to_string().contains("default backend"));
}
