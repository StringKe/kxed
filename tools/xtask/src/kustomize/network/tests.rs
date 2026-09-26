use super::validate;
use serde_json::{json, Value as JsonValue};
use serde_yaml_ng::Value;

fn port(number: i64, protocol: &str) -> JsonValue {
    json!({"port": number, "protocol": protocol})
}

fn fabric_rule() -> JsonValue {
    json!({
        "from": [{"podSelector": {"matchLabels": {"app.kubernetes.io/name": "kxed-full-backend"}}}],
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

fn policy(rules: Vec<JsonValue>) -> Vec<Value> {
    let document = json!({
        "apiVersion": "networking.k8s.io/v1",
        "kind": "NetworkPolicy",
        "metadata": {"name": "kxed-ingress"},
        "spec": {"ingress": rules}
    });
    vec![serde_yaml_ng::to_value(document).unwrap()]
}

fn rejection(rules: Vec<JsonValue>) -> String {
    validate(&policy(rules)).unwrap_err().to_string()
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
