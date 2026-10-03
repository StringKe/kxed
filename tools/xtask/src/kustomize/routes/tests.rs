use super::{
    validate, validate_backend_idle, validate_client_keepalive, validate_http_route,
    validate_ingress,
};
use serde_json::{json, Value as JsonValue};
use serde_yaml_ng::Value;

const OPERATIONS_PATHS: [&str; 2] = ["/healthz", "/readyz"];

fn document(value: JsonValue) -> Value {
    serde_yaml_ng::to_value(value).unwrap()
}

fn public_workload(management: bool) -> Value {
    let mut env = vec![json!({"name": "KXED_ENV", "value": "production"})];
    if management {
        env.push(json!({"name": "KXED__SERVER__MANAGEMENT__BIND", "value": "0.0.0.0:9090"}));
    }
    document(json!({
        "kind": "Deployment",
        "metadata": {"name": "kxed-public"},
        "spec": {"template": {"spec": {"containers": [{"env": env, "ports": [{"name": "http"}]}]}}}
    }))
}

fn without_operations_paths(mut documents: Vec<Value>, kind: &str) -> Vec<Value> {
    let rules = if kind == "Ingress" {
        documents[0]["spec"]["rules"][0]["http"]["paths"]
            .as_sequence_mut()
            .unwrap()
    } else {
        documents[0]["spec"]["rules"].as_sequence_mut().unwrap()
    };
    rules.retain(|rule| {
        let path = rule["path"]
            .as_str()
            .or_else(|| rule["matches"][0]["path"]["value"].as_str());
        !path.is_some_and(|path| OPERATIONS_PATHS.contains(&path))
    });
    documents
}

fn with_workload(mut documents: Vec<Value>, management: bool) -> Vec<Value> {
    documents.push(public_workload(management));
    documents
}

/// 配了运维端口的 public Pod 在 8080 对 `/healthz`、`/readyz` 返回 404，公网路由发布它们只会得到 404。
#[test]
fn a_separate_operations_port_forbids_public_probe_routes() {
    let ingress = with_workload(valid_documents(), true);
    let error = validate(&ingress, "deploy/k8s/ingress/split").unwrap_err();
    assert!(error.to_string().contains("operations port"), "{error:#}");
    validate(
        &with_workload(without_operations_paths(valid_documents(), "Ingress"), true),
        "deploy/k8s/ingress/split",
    )
    .unwrap();

    let error = validate_http_route(&http_route(Vec::new()), true).unwrap_err();
    assert!(error.to_string().contains("operations port"), "{error:#}");
    validate_http_route(
        &without_operations_paths(http_route(Vec::new()), "HTTPRoute"),
        true,
    )
    .unwrap();
}

#[test]
fn the_shared_business_port_must_publish_public_probe_routes() {
    validate(
        &with_workload(valid_documents(), false),
        "deploy/k8s/ingress/app",
    )
    .unwrap();
    let error = validate(
        &with_workload(
            without_operations_paths(valid_documents(), "Ingress"),
            false,
        ),
        "deploy/k8s/ingress/app",
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("exactly the public"),
        "{error:#}"
    );

    let error = validate_http_route(
        &without_operations_paths(http_route(Vec::new()), "HTTPRoute"),
        false,
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("exactly the public"),
        "{error:#}"
    );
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
fn rejects_a_second_host_rule() {
    let mut documents = valid_documents();
    let rules = documents[0]["spec"]["rules"].as_sequence_mut().unwrap();
    rules.push(document(
        json!({"host": "unexpected.example", "http": {"paths": []}}),
    ));
    let error = validate_ingress(&documents, false).unwrap_err();
    assert!(error.to_string().contains("one hostless rule"));
}

fn http_route(extra_rules: Vec<JsonValue>) -> Vec<Value> {
    let backend = json!([{"name": "kxed-http", "port": 8080}]);
    let mut rules: Vec<JsonValue> = [
        ("Exact", "/"),
        ("Exact", "/audit"),
        ("Exact", "/compute"),
        ("Exact", "/healthz"),
        ("Exact", "/plugins"),
        ("Exact", "/readyz"),
        ("Exact", "/ws"),
        ("PathPrefix", "/broadcast"),
        ("PathPrefix", "/jobs"),
        ("PathPrefix", "/push"),
    ]
    .into_iter()
    .map(|(path_type, value)| {
        json!({
            "matches": [{"path": {"type": path_type, "value": value}}],
            "backendRefs": backend
        })
    })
    .collect();
    rules.extend(extra_rules);
    vec![document(json!({
        "apiVersion": "gateway.networking.k8s.io/v1",
        "kind": "HTTPRoute",
        "metadata": {"name": "kxed-http"},
        "spec": {"rules": rules}
    }))]
}

#[test]
fn accepts_the_complete_public_http_route_surface() {
    validate_http_route(&http_route(Vec::new()), false).unwrap();
}

/// Gateway API 把没有 matches 的 rule 当作 PathPrefix "/"，会把 /metrics 等全部路径暴露出去。
#[test]
fn rejects_an_http_route_rule_that_matches_every_path() {
    let backend = json!([{"name": "kxed-http", "port": 8080}]);
    for rule in [
        json!({"backendRefs": backend}),
        json!({"matches": [], "backendRefs": backend}),
    ] {
        let error = validate_http_route(&http_route(vec![rule]), false).unwrap_err();
        assert!(error.to_string().contains("matches"), "{error:#}");
    }
}

fn backend_idle(idle: Option<&str>) -> Vec<Value> {
    let mut spec = json!({
        "targetRefs": [{"group": "gateway.networking.k8s.io", "kind": "HTTPRoute", "name": "kxed-http"}]
    });
    if let Some(idle) = idle {
        spec["timeout"] = json!({"http": {"connectionIdleTimeout": idle}});
    }
    vec![document(json!({
        "apiVersion": "gateway.envoyproxy.io/v1alpha1",
        "kind": "BackendTrafficPolicy",
        "metadata": {"name": "kxed-backend-idle"},
        "spec": spec
    }))]
}

/// Envoy 上游空闲连接默认保留 1h，长于应用 30s 的读头时限；缺策略或放宽上限都要被拒。
#[test]
fn the_backend_idle_timeout_stays_below_the_application_header_timeout() {
    validate_backend_idle(&backend_idle(Some("20s"))).unwrap();
    for documents in [Vec::new(), backend_idle(None), backend_idle(Some("1h"))] {
        let error = validate_backend_idle(&documents).unwrap_err();
        assert!(error.to_string().contains("kxed-backend-idle"), "{error:#}");
    }
}

fn client_keepalive(idle: &str) -> Vec<Value> {
    vec![document(json!({
        "apiVersion": "gateway.envoyproxy.io/v1alpha1",
        "kind": "ClientTrafficPolicy",
        "metadata": {"name": "kxed-client-keepalive"},
        "spec": {"tcpKeepalive": {"idleTime": idle, "interval": "10s", "probes": 3}}
    }))]
}

/// Envoy 默认不在下游连接上开 keepalive，静默消失的客户端要等 1h 空闲上限；缺策略或改动探测参数都要被拒。
#[test]
fn the_client_keepalive_detects_a_silent_peer_like_the_application() {
    validate_client_keepalive(&client_keepalive("30s")).unwrap();
    for documents in [Vec::new(), client_keepalive("2h")] {
        let error = validate_client_keepalive(&documents).unwrap_err();
        assert!(
            error.to_string().contains("kxed-client-keepalive"),
            "{error:#}"
        );
    }
}

#[test]
fn rejects_a_default_backend() {
    let mut documents = valid_documents();
    documents[0]["spec"]["defaultBackend"] = document(json!({
        "service": {"name": "unexpected", "port": {"number": 8080}}
    }));
    let error = validate_ingress(&documents, false).unwrap_err();
    assert!(error.to_string().contains("default backend"));
}
