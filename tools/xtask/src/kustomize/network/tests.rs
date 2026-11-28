use super::validate;
use serde_json::{json, Value as JsonValue};
use serde_norway::Value;

fn port(number: i64, protocol: &str) -> JsonValue {
    json!({"port": number, "protocol": protocol})
}

fn fabric_rule() -> JsonValue {
    json!({
        "from": [{"podSelector": {"matchLabels": {"app.kubernetes.io/name": "kxed-example-full-backend"}}}],
        "ports": [port(7900, "TCP"), port(7901, "UDP")]
    })
}

fn public_rule() -> JsonValue {
    json!({"ports": [port(8080, "TCP"), port(9443, "TCP"), port(9444, "UDP")]})
}

fn management_rule() -> JsonValue {
    json!({
        "from": [{"namespaceSelector": {"matchLabels": {"kxed.io/metrics-scraper": "true"}}}],
        "ports": [port(9090, "TCP")]
    })
}

fn dns_egress() -> JsonValue {
    json!({
        "to": [{"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "kube-system"}}}],
        "ports": [port(53, "UDP"), port(53, "TCP")]
    })
}

fn fabric_egress() -> JsonValue {
    json!({
        "to": [{"podSelector": {"matchLabels": {"app.kubernetes.io/name": "kxed-example-full-backend"}}}],
        "ports": [port(7900, "TCP"), port(7901, "UDP")]
    })
}

fn data_egress() -> JsonValue {
    json!({"ports": [port(5432, "TCP"), port(3306, "TCP"), port(4000, "TCP"), port(6379, "TCP")]})
}

fn documents(ingress: Vec<JsonValue>, egress: Vec<JsonValue>) -> Vec<Value> {
    let selector = json!({"matchLabels": {"app.kubernetes.io/name": "kxed-example-full-backend"}});
    [
        json!({
            "apiVersion": "networking.k8s.io/v1",
            "kind": "NetworkPolicy",
            "metadata": {"name": "kxed-ingress"},
            "spec": {"ingress": ingress}
        }),
        json!({
            "apiVersion": "networking.k8s.io/v1",
            "kind": "NetworkPolicy",
            "metadata": {"name": "kxed-egress"},
            "spec": {"podSelector": selector, "policyTypes": ["Egress"], "egress": egress}
        }),
    ]
    .into_iter()
    .map(|document| serde_norway::to_value(document).unwrap())
    .collect()
}

fn policy(rules: Vec<JsonValue>) -> Vec<Value> {
    documents(rules, vec![dns_egress(), fabric_egress(), data_egress()])
}

fn rejection(rules: Vec<JsonValue>) -> String {
    validate(&policy(rules)).unwrap_err().to_string()
}

fn egress_rejection(rules: Vec<JsonValue>) -> String {
    let ingress = vec![fabric_rule(), public_rule(), management_rule()];
    validate(&documents(ingress, rules))
        .unwrap_err()
        .to_string()
}

#[test]
fn egress_allows_only_dns_fabric_and_data_ports() {
    let open = egress_rejection(vec![
        dns_egress(),
        fabric_egress(),
        json!({"to": [{"ipBlock": {"cidr": "0.0.0.0/0"}}]}),
    ]);
    assert!(open.contains("every port"), "{open}");
    let https = egress_rejection(vec![
        dns_egress(),
        fabric_egress(),
        json!({"ports": [port(443, "TCP")]}),
    ]);
    assert!(
        https.contains("may only open DNS, Fabric and database"),
        "{https}"
    );
    let range = egress_rejection(vec![
        dns_egress(),
        fabric_egress(),
        json!({"ports": [{"port": 5000, "endPort": 7000, "protocol": "TCP"}]}),
    ]);
    assert!(range.contains("may only open"), "{range}");
}

#[test]
fn egress_dns_and_fabric_rules_are_restricted_and_required() {
    let mut wide_dns = dns_egress();
    wide_dns["to"] = json!([{"namespaceSelector": {}}]);
    let error = egress_rejection(vec![wide_dns, fabric_egress()]);
    assert!(error.contains("kube-system"), "{error}");
    let mut wide_fabric = fabric_egress();
    wide_fabric["to"][0]["namespaceSelector"] = json!({});
    let error = egress_rejection(vec![dns_egress(), wide_fabric]);
    assert!(
        error.contains("same-namespace kxed application Pods"),
        "{error}"
    );
    let error = egress_rejection(vec![fabric_egress(), data_egress()]);
    assert!(error.contains("must allow DNS"), "{error}");
    let error = egress_rejection(vec![dns_egress(), data_egress()]);
    assert!(error.contains("must allow Fabric"), "{error}");
}

#[test]
fn accepts_restricted_fabric_and_management_rules() {
    validate(&policy(vec![
        fabric_rule(),
        public_rule(),
        management_rule(),
    ]))
    .unwrap();
}

fn renamed(document: &Value, name: &str) -> Value {
    let text = serde_norway::to_string(document)
        .unwrap()
        .replace("kxed-example-full-backend", name);
    serde_norway::from_str(&text).unwrap()
}

/// 应用名不固定：通用基座的 `kxed-app` 同样通过，Fabric 规则指向 kxed-egress 没选中的名字时拒绝。
#[test]
fn fabric_rules_follow_the_application_name_the_egress_policy_selects() {
    let rules = || vec![fabric_rule(), public_rule(), management_rule()];
    let template: Vec<Value> = policy(rules())
        .iter()
        .map(|document| renamed(document, "kxed-app"))
        .collect();
    validate(&template).unwrap();
    let mut mixed = policy(rules());
    mixed[1] = renamed(&mixed[1], "kxed-app");
    let error = validate(&mixed).unwrap_err().to_string();
    assert!(error.contains("Fabric ingress must only accept"), "{error}");
    let mut unnamed = policy(rules());
    unnamed[1]["spec"]["podSelector"] = serde_norway::to_value(json!({})).unwrap();
    let error = validate(&unnamed).unwrap_err().to_string();
    assert!(
        error.contains("must select the kxed application Pods"),
        "{error}"
    );
}

#[test]
fn rejects_a_management_port_open_to_every_source() {
    let mut open = public_rule();
    open["ports"]
        .as_array_mut()
        .unwrap()
        .push(port(9090, "TCP"));
    let error = rejection(vec![fabric_rule(), open]);
    assert!(
        error.contains("management port 9090 must have its own ingress rule"),
        "{error}"
    );
    let error = rejection(vec![
        fabric_rule(),
        public_rule(),
        json!({"ports": [port(9090, "TCP")]}),
    ]);
    assert!(error.contains("kxed.io/metrics-scraper=true"), "{error}");
}

#[test]
fn rejects_management_peers_wider_than_scraper_namespaces() {
    let mut wide = management_rule();
    wide["from"][0]["podSelector"] = json!({});
    let error = rejection(vec![fabric_rule(), public_rule(), wide]);
    assert!(error.contains("kxed.io/metrics-scraper=true"), "{error}");
    let mut any = management_rule();
    any["from"] = json!([{"ipBlock": {"cidr": "0.0.0.0/0"}}]);
    let error = rejection(vec![fabric_rule(), public_rule(), any]);
    assert!(error.contains("kxed.io/metrics-scraper=true"), "{error}");
}

fn forwarded_headers_policy(rules: Vec<JsonValue>) -> Vec<Value> {
    let mut documents = policy(rules);
    let env =
        json!([{"name": "KXED__SECURITY__TRUSTED_PROXY__POLICY", "value": "forwarded_headers"}]);
    let deployment = json!({
        "apiVersion": "apps/v1",
        "kind": "Deployment",
        "metadata": {"name": "kxed-public"},
        "spec": {"template": {"spec": {"containers": [{"name": "app", "env": env}]}}}
    });
    documents.push(serde_norway::to_value(deployment).unwrap());
    documents
}

fn http_rule(from: Option<JsonValue>) -> JsonValue {
    let mut rule = json!({"ports": [port(8080, "TCP")]});
    if let Some(from) = from {
        rule["from"] = from;
    }
    rule
}

#[test]
fn forwarded_headers_restricts_http_to_labeled_ingress_namespaces() {
    let streams = json!({"ports": [port(9443, "TCP"), port(9444, "UDP")]});
    let labeled = json!([{"namespaceSelector": {"matchLabels": {"kxed.io/http-ingress": "true"}}}]);
    let rules = |http| vec![fabric_rule(), http, streams.clone(), management_rule()];
    validate(&forwarded_headers_policy(rules(http_rule(Some(
        labeled.clone(),
    )))))
    .unwrap();
    validate(&policy(rules(http_rule(None)))).unwrap();
    let wide = [
        None,
        Some(json!([{"namespaceSelector": {}}])),
        Some(json!([{"ipBlock": {"cidr": "0.0.0.0/0"}}])),
        Some(
            json!([{"namespaceSelector": {"matchLabels": {"kxed.io/http-ingress": "true"}}, "podSelector": {}}]),
        ),
    ];
    for from in wide {
        let error = validate(&forwarded_headers_policy(rules(http_rule(from))))
            .unwrap_err()
            .to_string();
        assert!(error.contains("kxed.io/http-ingress=true"), "{error}");
    }
    let shared = validate(&forwarded_headers_policy(vec![
        fabric_rule(),
        public_rule(),
        management_rule(),
    ]))
    .unwrap_err()
    .to_string();
    assert!(shared.contains("kxed.io/http-ingress=true"), "{shared}");
}

/// Kubernetes 把不写 ports 的 ingress rule 当作放行全部端口。
#[test]
fn rejects_a_rule_without_ports() {
    for extra in [
        json!({}),
        json!({"from": [{"namespaceSelector": {}}]}),
        json!({"from": [{"namespaceSelector": {}}], "ports": []}),
    ] {
        let error = rejection(vec![fabric_rule(), public_rule(), management_rule(), extra]);
        assert!(error.contains("every port"), "{error}");
    }
}

#[test]
fn rejects_port_ranges_that_cover_fabric_or_management_ports() {
    for (start, end) in [(7000, 8000), (7901, 7901), (9000, 9100)] {
        let range = json!({"ports": [{"port": start, "endPort": end, "protocol": "TCP"}]});
        let error = rejection(vec![fabric_rule(), public_rule(), management_rule(), range]);
        assert!(
            error.contains("Fabric ports must not share")
                || error.contains("management port 9090 must have its own"),
            "{start}-{end}: {error}"
        );
    }
    let harmless = json!({"ports": [{"port": 10000, "endPort": 10100, "protocol": "TCP"}]});
    validate(&policy(vec![
        fabric_rule(),
        public_rule(),
        management_rule(),
        harmless,
    ]))
    .unwrap();
}

#[test]
fn rejects_fabric_ports_in_an_unrestricted_rule_and_a_missing_management_rule() {
    let mut leaked = public_rule();
    leaked["ports"]
        .as_array_mut()
        .unwrap()
        .push(port(7900, "TCP"));
    let error = rejection(vec![fabric_rule(), leaked, management_rule()]);
    assert!(error.contains("Fabric ports must not share"), "{error}");
    let error = rejection(vec![fabric_rule(), public_rule()]);
    assert!(
        error.contains("restricted management ingress rule"),
        "{error}"
    );
}
