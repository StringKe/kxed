use super::{
    validate, validate_backend_idle, validate_client_keepalive, validate_http_route,
    validate_ingress,
};
use serde_json::{json, Value as JsonValue};
use serde_norway::Value;

fn document(value: JsonValue) -> Value {
    serde_norway::to_value(value).unwrap()
}

/// 探针只在运维端口应答，业务端口对它们返回 404；公网路由发布它们只会让外部探测得到 404。
#[test]
fn public_routes_never_publish_probe_paths() {
    validate(&valid_documents(), "deploy/k8s/ingress/app").unwrap();
    validate_http_route(&http_route(Vec::new())).unwrap();
    for probe in ["/healthz", "/readyz"] {
        let mut ingress = valid_documents();
        ingress[0]["spec"]["rules"][0]["http"]["paths"]
            .as_sequence_mut()
            .unwrap()
            .push(document(ingress_path(probe, "Exact")));
        let error = validate(&ingress, "deploy/k8s/ingress/split").unwrap_err();
        assert!(error.to_string().contains("operations port"), "{error:#}");

        let backend = json!([{"name": "kxed-http", "port": 8080}]);
        let rule = json!({"matches": [{"path": {"type": "Exact", "value": probe}}], "backendRefs": backend});
        let error = validate_http_route(&http_route(vec![rule])).unwrap_err();
        assert!(error.to_string().contains("operations port"), "{error:#}");
    }
}

#[test]
fn a_missing_public_path_is_rejected() {
    let mut ingress = valid_documents();
    ingress[0]["spec"]["rules"][0]["http"]["paths"]
        .as_sequence_mut()
        .unwrap()
        .pop();
    let error = validate(&ingress, "deploy/k8s/ingress/app").unwrap_err();
    assert!(
        error.to_string().contains("exactly the public"),
        "{error:#}"
    );
}

fn ingress_path(path: &str, path_type: &str) -> JsonValue {
    json!({
        "path": path,
        "pathType": path_type,
        "backend": {"service": {"name": "kxed-http", "port": {"number": 8080}}}
    })
}

fn public_paths() -> Vec<JsonValue> {
    [
        ("/", "Exact"),
        ("/audit", "Exact"),
        ("/broadcast", "Prefix"),
        ("/compute", "Exact"),
        ("/jobs", "Prefix"),
        ("/plugins", "Exact"),
        ("/push", "Prefix"),
        ("/ws", "Exact"),
    ]
    .into_iter()
    .map(|(path, path_type)| ingress_path(path, path_type))
    .collect()
}

fn valid_documents() -> Vec<Value> {
    vec![
        document(json!({
            "apiVersion": "networking.k8s.io/v1",
            "kind": "Ingress",
            "metadata": {
                "name": "kxed-http",
                "annotations": {"traefik.ingress.kubernetes.io/router.middlewares": "kxed-kxed-client-limit@kubernetescrd"}
            },
            "spec": {
                "ingressClassName": "traefik",
                "rules": [{"http": {"paths": public_paths()}}]
            }
        })),
        document(json!({
            "apiVersion": "traefik.io/v1alpha1",
            "kind": "Middleware",
            "metadata": {"name": "kxed-client-limit"},
            "spec": {"inFlightReq": {"amount": 256, "sourceCriterion": {"ipStrategy": {}}}}
        })),
        document(json!({
            "apiVersion": "traefik.io/v1alpha1",
            "kind": "ServersTransport",
            "metadata": {"name": "kxed-upstream"},
            "spec": {"forwardingTimeouts": {"idleConnTimeout": "20s"}}
        })),
        document(json!({
            "apiVersion": "v1",
            "kind": "Service",
            "metadata": {
                "name": "kxed-http",
                "annotations": {"traefik.ingress.kubernetes.io/service.serverstransport": "kxed-kxed-upstream@kubernetescrd"}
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
    let error = validate_ingress(&documents).unwrap_err();
    assert!(error.to_string().contains("one hostless rule"));
}

fn http_route(extra_rules: Vec<JsonValue>) -> Vec<Value> {
    let backend = json!([{"name": "kxed-http", "port": 8080}]);
    let mut rules: Vec<JsonValue> = [
        ("Exact", "/"),
        ("Exact", "/audit"),
        ("Exact", "/compute"),
        ("Exact", "/plugins"),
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
    validate_http_route(&http_route(Vec::new())).unwrap();
}

/// Gateway API 把没有 matches 的 rule 当作 PathPrefix "/"，会把 /metrics 等全部路径暴露出去。
#[test]
fn rejects_an_http_route_rule_that_matches_every_path() {
    let backend = json!([{"name": "kxed-http", "port": 8080}]);
    for rule in [
        json!({"backendRefs": backend}),
        json!({"matches": [], "backendRefs": backend}),
    ] {
        let error = validate_http_route(&http_route(vec![rule])).unwrap_err();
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

/// 工作负载豁免了 controller 网段，controller 不限单客户端并发时一个客户端就能占满全进程的连接名额。
#[test]
fn the_ingress_caps_connections_per_client() {
    let mut unreferenced = valid_documents();
    unreferenced[0]["metadata"]["annotations"] = document(json!({}));
    let mut uncapped = valid_documents();
    uncapped[1]["spec"]["inFlightReq"]["amount"] = document(json!(0));
    let mut by_host = valid_documents();
    by_host[1]["spec"]["inFlightReq"]["sourceCriterion"] = document(json!({}));
    let mut missing = valid_documents();
    missing.remove(1);
    for (documents, needle) in [
        (unreferenced, "router.middlewares"),
        (uncapped, "kxed-client-limit"),
        (by_host, "kxed-client-limit"),
        (missing, "kxed-client-limit"),
    ] {
        let error = validate_ingress(&documents).unwrap_err();
        assert!(error.to_string().contains(needle), "{error:#}");
    }
}

/// Traefik 上游空闲连接默认保留 90s，长于应用 30s 的读头时限；缺传输配置、放宽上限或 Service 不引用都要被拒。
#[test]
fn the_upstream_idle_timeout_stays_below_the_application_header_timeout() {
    let mut relaxed = valid_documents();
    relaxed[2]["spec"]["forwardingTimeouts"]["idleConnTimeout"] = document(json!("90s"));
    let mut unreferenced = valid_documents();
    unreferenced[3]["metadata"]["annotations"] = document(json!({}));
    let mut missing = valid_documents();
    missing.remove(2);
    for documents in [relaxed, unreferenced, missing] {
        let error = validate_ingress(&documents).unwrap_err();
        let message = error.to_string();
        assert!(
            message.contains("kxed-upstream") || message.contains("serverstransport"),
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
    let error = validate_ingress(&documents).unwrap_err();
    assert!(error.to_string().contains("default backend"));
}
