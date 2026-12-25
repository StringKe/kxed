#[cfg(test)]
mod tests;

use super::json_path::{contract, integer, keyed_by, one, sequence, sequence_or_empty, text};
use anyhow::Result;
use serde_norway::Value;
use std::collections::HashMap;

/// 每个 workload 都把探针放在不经 Service 暴露的运维端口，业务端口对这两条路径返回 404。
const OPERATIONS_PATHS: [&str; 2] = ["/healthz", "/readyz"];
const ROUTER_MIDDLEWARES: &str = "traefik.ingress.kubernetes.io/router.middlewares";
const CLIENT_LIMIT_REF: &str = "kxed-kxed-client-limit@kubernetescrd";
const SERVERS_TRANSPORT: &str = "traefik.ingress.kubernetes.io/service.serverstransport";
const UPSTREAM_REF: &str = "kxed-kxed-upstream@kubernetescrd";

pub(crate) fn validate(documents: &[Value], overlay: &str) -> Result<()> {
    if overlay.contains("gateway-api") {
        validate_gateway_api(documents)
    } else if overlay.contains("ingress") {
        validate_ingress(documents)
    } else {
        Ok(())
    }
}

fn validate_gateway_api(documents: &[Value]) -> Result<()> {
    let gateway_class = one(documents, "GatewayClass", "kxed-envoy")?;
    contract(
        super::json_path::at(gateway_class, &["metadata", "namespace"]).is_none_or(Value::is_null),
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
    validate_http_route(documents)?;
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

fn validate_http_route(documents: &[Value]) -> Result<()> {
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
    validate_paths(paths, "HTTPRoute/kxed-http")
}

fn validate_paths(mut paths: Vec<(&str, &str)>, route: &str) -> Result<()> {
    paths.sort();
    contract(
        !paths
            .iter()
            .any(|(_, value)| OPERATIONS_PATHS.contains(value)),
        format!(
            "{route} must not publish /healthz or /readyz; workloads serve them only on their operations port"
        ),
    )?;
    contract(
        paths == expected_http_paths(),
        format!("{route} must expose exactly the public HTTP and WebSocket paths"),
    )
}

fn validate_ingress(documents: &[Value]) -> Result<()> {
    let ingress = one(documents, "Ingress", "kxed-http")?;
    contract(
        text(ingress, &["apiVersion"]) == Some("networking.k8s.io/v1"),
        "Ingress/kxed-http must use networking.k8s.io/v1",
    )?;
    contract(
        text(ingress, &["spec", "ingressClassName"]) == Some("traefik"),
        "Ingress/kxed-http must select the traefik IngressClass",
    )?;
    contract(
        super::json_path::at(ingress, &["spec", "defaultBackend"]).is_none_or(Value::is_null),
        "Ingress/kxed-http must not expose a default backend",
    )?;
    contract(
        text(ingress, &["metadata", "annotations", ROUTER_MIDDLEWARES]) == Some(CLIENT_LIMIT_REF),
        format!("Ingress/kxed-http must set {ROUTER_MIDDLEWARES}: {CLIENT_LIMIT_REF}"),
    )?;
    validate_client_limit(documents)?;
    validate_upstream_transport(documents)?;
    let rules = sequence(ingress, &["spec", "rules"], "Ingress/kxed-http rules")?;
    contract(
        rules.len() == 1,
        "Ingress/kxed-http must have one hostless rule",
    )?;
    let rule = &rules[0];
    contract(
        super::json_path::at(rule, &["host"]).is_none_or(Value::is_null),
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
    validate_paths(paths, "Ingress/kxed-http")?;
    for name in ["kxed-tcp", "kxed-udp"] {
        contract(
            text(one(documents, "Service", name)?, &["spec", "type"]) == Some("LoadBalancer"),
            format!("Ingress overlay Service/{name} must be LoadBalancer"),
        )?;
    }
    Ok(())
}

/// 工作负载豁免了 controller 网段，controller 不限单客户端并发时一个客户端就能占满全进程的连接名额。
fn validate_client_limit(documents: &[Value]) -> Result<()> {
    let limit = one(documents, "Middleware", "kxed-client-limit")?;
    contract(
        text(limit, &["apiVersion"]) == Some("traefik.io/v1alpha1")
            && integer(limit, &["spec", "inFlightReq", "amount"]) == Some(256)
            && super::json_path::at(
                limit,
                &["spec", "inFlightReq", "sourceCriterion", "ipStrategy"],
            )
            .is_some_and(|strategy| !strategy.is_null()),
        "Middleware/kxed-client-limit must cap inFlightReq at 256 per client IP: the workload exempts the controller network",
    )
}

/// 应用关闭空闲 30s 的 keep-alive 连接，上游空闲上限必须更短，且 kxed-http 要引用这份传输配置。
fn validate_upstream_transport(documents: &[Value]) -> Result<()> {
    let transport = one(documents, "ServersTransport", "kxed-upstream")?;
    contract(
        text(transport, &["apiVersion"]) == Some("traefik.io/v1alpha1")
            && text(
                transport,
                &["spec", "forwardingTimeouts", "idleConnTimeout"],
            ) == Some("20s"),
        "ServersTransport/kxed-upstream must set forwardingTimeouts.idleConnTimeout to 20s",
    )?;
    contract(
        text(
            one(documents, "Service", "kxed-http")?,
            &["metadata", "annotations", SERVERS_TRANSPORT],
        ) == Some(UPSTREAM_REF),
        format!("Service/kxed-http must set {SERVERS_TRANSPORT}: {UPSTREAM_REF}"),
    )
}

fn expected_http_paths() -> Vec<(&'static str, &'static str)> {
    vec![
        ("Exact", "/"),
        ("Exact", "/audit"),
        ("Exact", "/compute"),
        ("Exact", "/plugins"),
        ("Exact", "/ws"),
        ("PathPrefix", "/broadcast"),
        ("PathPrefix", "/jobs"),
        ("PathPrefix", "/push"),
    ]
}
