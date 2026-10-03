#[cfg(test)]
mod tests;

use super::helpers::{contract, integer, keyed_by, one, sequence, sequence_or_empty, text};
use anyhow::Result;
use serde_yaml_ng::Value;
use std::collections::HashMap;

const OPERATIONS_PATHS: [&str; 2] = ["/healthz", "/readyz"];

pub(crate) fn validate(documents: &[Value], overlay: &str) -> Result<()> {
    let separated = super::operations::public_http_separates_operations(documents)?;
    if overlay.contains("gateway-api") {
        validate_gateway_api(documents, separated)
    } else if overlay.contains("ingress") {
        validate_ingress(documents, separated)
    } else {
        Ok(())
    }
}

fn validate_gateway_api(documents: &[Value], separated: bool) -> Result<()> {
    let gateway_class = one(documents, "GatewayClass", "kxed-envoy")?;
    contract(
        super::helpers::at(gateway_class, &["metadata", "namespace"]).is_none_or(Value::is_null),
        "GatewayClass/kxed-envoy must remain cluster-scoped",
    )?;

    let gateway = one(documents, "Gateway", "kxed")?;
    let listeners = gateway_listeners(gateway)?;
    contract(
        listeners.len() == 3
            && listeners.get("http") == Some(&("HTTP", 80))
            && listeners.get("business-tcp") == Some(&("TCP", 9443))
            && listeners.get("business-udp") == Some(&("UDP", 9444)),
        "Gateway/kxed must expose HTTP, TCP and UDP listeners",
    )?;

    for (kind, name, section, backend, port) in [
        ("HTTPRoute", "kxed-http", "http", "kxed-http", 8080),
        ("TCPRoute", "kxed-tcp", "business-tcp", "kxed-tcp", 9443),
        ("UDPRoute", "kxed-udp", "business-udp", "kxed-udp", 9444),
    ] {
        validate_route(documents, kind, name, section, backend, port)?;
    }
    validate_http_route(documents, separated)?;
    validate_backend_idle(documents)?;
    validate_client_keepalive(documents)
}

fn validate_client_keepalive(documents: &[Value]) -> Result<()> {
    let policy = one(documents, "ClientTrafficPolicy", "kxed-client-keepalive")?;
    let keepalive = |field: &str| text(policy, &["spec", "tcpKeepalive", field]);
    contract(
        text(policy, &["apiVersion"]) == Some("gateway.envoyproxy.io/v1alpha1")
            && keepalive("idleTime") == Some("30s")
            && keepalive("interval") == Some("10s")
            && policy
                .get("spec")
                .and_then(|spec| spec.get("tcpKeepalive"))
                .and_then(|tcp| tcp.get("probes"))
                .and_then(Value::as_i64)
                == Some(3),
        "ClientTrafficPolicy/kxed-client-keepalive must set tcpKeepalive idleTime 30s, interval 10s and probes 3",
    )
}

fn validate_backend_idle(documents: &[Value]) -> Result<()> {
    let policy = one(documents, "BackendTrafficPolicy", "kxed-backend-idle")?;
    contract(
        text(policy, &["apiVersion"]) == Some("gateway.envoyproxy.io/v1alpha1"),
        "BackendTrafficPolicy/kxed-backend-idle must use gateway.envoyproxy.io/v1alpha1",
    )?;
    let targets = sequence(
        policy,
        &["spec", "targetRefs"],
        "BackendTrafficPolicy/kxed-backend-idle targetRefs",
    )?;
    contract(
        targets.len() == 1
            && text(&targets[0], &["group"]) == Some("gateway.networking.k8s.io")
            && text(&targets[0], &["kind"]) == Some("HTTPRoute")
            && text(&targets[0], &["name"]) == Some("kxed-http"),
        "BackendTrafficPolicy/kxed-backend-idle must target HTTPRoute/kxed-http only",
    )?;
    contract(
        text(
            policy,
            &["spec", "timeout", "http", "connectionIdleTimeout"],
        ) == Some("20s"),
        "BackendTrafficPolicy/kxed-backend-idle must set timeout.http.connectionIdleTimeout to 20s",
    )
}

fn gateway_listeners(gateway: &Value) -> Result<HashMap<&str, (&str, i64)>> {
    let items = sequence(gateway, &["spec", "listeners"], "Gateway/kxed listeners")?;
    let keyed = keyed_by(items, "name", "Gateway/kxed listener")?;
    keyed
        .into_iter()
        .map(|(name, listener)| {
            let protocol = text(listener, &["protocol"]).ok_or_else(|| {
                anyhow::anyhow!("Gateway/kxed listener protocol must be a string")
            })?;
            let port = integer(listener, &["port"])
                .ok_or_else(|| anyhow::anyhow!("Gateway/kxed listener port must be an integer"))?;
            Ok((name, (protocol, port)))
        })
        .collect()
}

fn validate_route(
    documents: &[Value],
    kind: &str,
    name: &str,
    section: &str,
    backend: &str,
    port: i64,
) -> Result<()> {
    let route = one(documents, kind, name)?;
    contract(
        text(route, &["apiVersion"]) == Some("gateway.networking.k8s.io/v1"),
        format!("{kind}/{name} must use Gateway API v1"),
    )?;
    let parents = sequence(
        route,
        &["spec", "parentRefs"],
        &format!("{kind}/{name} parentRefs"),
    )?;
    contract(
        parents.len() == 1,
        format!("{kind}/{name} must have one parentRef"),
    )?;
    let parent = &parents[0];
    contract(
        text(parent, &["name"]) == Some("kxed") && text(parent, &["sectionName"]) == Some(section),
        format!("{kind}/{name} must target its named Gateway listener"),
    )?;
    let rules = sequence(route, &["spec", "rules"], &format!("{kind}/{name} rules"))?;
    contract(
        rules.len() == 1,
        format!("{kind}/{name} must have one rule"),
    )?;
    let backends = sequence(
        &rules[0],
        &["backendRefs"],
        &format!("{kind}/{name} backendRefs"),
    )?;
    contract(
        backends.len() == 1,
        format!("{kind}/{name} must have one backendRef"),
    )?;
    let backend_ref = &backends[0];
    contract(
        text(backend_ref, &["name"]) == Some(backend)
            && integer(backend_ref, &["port"]) == Some(port),
        format!("{kind}/{name} must target the correct Service port"),
    )
}

fn validate_http_route(documents: &[Value], separated: bool) -> Result<()> {
    let route = one(documents, "HTTPRoute", "kxed-http")?;
    let rules = sequence(route, &["spec", "rules"], "HTTPRoute/kxed-http rules")?;
    let mut paths = Vec::new();
    for rule in rules {
        let backends = sequence(rule, &["backendRefs"], "HTTPRoute/kxed-http backendRefs")?;
        contract(
            backends.len() == 1,
            "HTTPRoute/kxed-http must have one backendRef",
        )?;
        let backend = &backends[0];
        contract(
            text(backend, &["name"]) == Some("kxed-http")
                && integer(backend, &["port"]) == Some(8080),
            "every HTTPRoute/kxed-http rule must target Service/kxed-http:8080",
        )?;
        let matches = sequence_or_empty(rule, "matches", "HTTPRoute/kxed-http matches")?;
        contract(
            !matches.is_empty(),
            "every HTTPRoute/kxed-http rule must list matches; a rule without matches serves every path",
        )?;
        for route_match in matches {
            let path_type = text(route_match, &["path", "type"])
                .ok_or_else(|| anyhow::anyhow!("HTTPRoute path type must be a string"))?;
            let value = text(route_match, &["path", "value"])
                .ok_or_else(|| anyhow::anyhow!("HTTPRoute path value must be a string"))?;
            paths.push((path_type, value));
        }
    }
    validate_paths(paths, separated, "HTTPRoute/kxed-http")
}

fn validate_paths(mut paths: Vec<(&str, &str)>, separated: bool, route: &str) -> Result<()> {
    paths.sort();
    if separated {
        contract(
            !paths.iter().any(|(_, value)| OPERATIONS_PATHS.contains(value)),
            format!("{route} must not publish /healthz or /readyz; the public workload serves them only on its operations port"),
        )?;
    }
    contract(
        paths == expected_http_paths(separated),
        format!("{route} must expose exactly the public HTTP and WebSocket paths"),
    )
}

fn validate_ingress(documents: &[Value], separated: bool) -> Result<()> {
    let ingress = one(documents, "Ingress", "kxed-http")?;
    contract(
        text(ingress, &["apiVersion"]) == Some("networking.k8s.io/v1"),
        "Ingress/kxed-http must use networking.k8s.io/v1",
    )?;
    contract(
        text(ingress, &["spec", "ingressClassName"]) == Some("nginx"),
        "Ingress/kxed-http must select the nginx IngressClass",
    )?;
    contract(
        super::helpers::at(ingress, &["spec", "defaultBackend"]).is_none_or(Value::is_null),
        "Ingress/kxed-http must not expose a default backend",
    )?;
    let rules = sequence(ingress, &["spec", "rules"], "Ingress/kxed-http rules")?;
    contract(
        rules.len() == 1,
        "Ingress/kxed-http must have one hostless rule",
    )?;
    let rule = &rules[0];
    contract(
        super::helpers::at(rule, &["host"]).is_none_or(Value::is_null),
        "Ingress/kxed-http must remain hostless",
    )?;
    let public_paths = sequence(rule, &["http", "paths"], "Ingress/kxed-http paths")?;
    let mut paths = Vec::new();
    for path in public_paths {
        contract(
            text(path, &["backend", "service", "name"]) == Some("kxed-http")
                && integer(path, &["backend", "service", "port", "number"]) == Some(8080),
            "every Ingress/kxed-http path must target Service/kxed-http:8080",
        )?;
        let path_type = text(path, &["pathType"])
            .ok_or_else(|| anyhow::anyhow!("Ingress pathType must be a string"))?;
        let path_type = if path_type == "Prefix" {
            "PathPrefix"
        } else {
            path_type
        };
        let value = text(path, &["path"])
            .ok_or_else(|| anyhow::anyhow!("Ingress path must be a string"))?;
        paths.push((path_type, value));
    }
    validate_paths(paths, separated, "Ingress/kxed-http")?;
    for name in ["kxed-tcp", "kxed-udp"] {
        contract(
            text(one(documents, "Service", name)?, &["spec", "type"]) == Some("LoadBalancer"),
            format!("Ingress overlay Service/{name} must be LoadBalancer"),
        )?;
    }
    Ok(())
}

fn expected_http_paths(separated: bool) -> Vec<(&'static str, &'static str)> {
    let mut paths = vec![
        ("Exact", "/"),
        ("Exact", "/audit"),
        ("Exact", "/compute"),
        ("Exact", "/plugins"),
        ("Exact", "/ws"),
        ("PathPrefix", "/broadcast"),
        ("PathPrefix", "/jobs"),
        ("PathPrefix", "/push"),
    ];
    if !separated {
        paths.extend(OPERATIONS_PATHS.map(|path| ("Exact", path)));
    }
    paths.sort();
    paths
}
