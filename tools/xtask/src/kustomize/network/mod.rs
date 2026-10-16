use super::json_path::{self, contract, integer, one, sequence, text};
use super::operations::MANAGEMENT_PORT;
use anyhow::Result;
use serde_norway::Value;

mod egress;
#[cfg(test)]
mod tests;

const FABRIC_PORTS: [i64; 2] = [7900, 7901];
const HTTP_PORT: i64 = 8080;
const SCRAPER_LABEL: &str = "kxed.io/metrics-scraper";
const HTTP_INGRESS_LABEL: &str = "kxed.io/http-ingress";
const APP_LABEL: &str = "app.kubernetes.io/name";
const TRUSTED_PROXY_KEY: &str = "KXED__SECURITY__TRUSTED_PROXY__POLICY";

/// 应用名取自 kxed-egress 选中的 Pod 标签：通用基座写 `kxed-app`，各应用 overlay 换成自己的名字，Fabric 规则都要指向同一个名字。
pub(super) fn validate(documents: &[Value]) -> Result<()> {
    let policy = one(documents, "NetworkPolicy", "kxed-egress")?;
    let app = text(policy, &["spec", "podSelector", "matchLabels", APP_LABEL]).unwrap_or_default();
    contract(
        !app.is_empty(),
        format!("NetworkPolicy/kxed-egress must select the kxed application Pods by {APP_LABEL}"),
    )?;
    validate_ingress(documents, app)?;
    egress::validate(documents, app)
}

fn validate_ingress(documents: &[Value], app: &str) -> Result<()> {
    let policy = one(documents, "NetworkPolicy", "kxed-ingress")?;
    let ingress = sequence(
        policy,
        &["spec", "ingress"],
        "NetworkPolicy/kxed-ingress ingress",
    )?;
    let (mut fabric, mut management) = (false, false);
    let forwarded = trusts_forwarded_headers(documents);
    for rule in ingress {
        let ports = rule_ports(rule, "kxed-ingress")?;
        contract(
            !ports.is_empty(),
            "every NetworkPolicy/kxed-ingress rule must list ports; a rule without ports opens every port",
        )?;
        let covers = |port: i64| {
            ports
                .iter()
                .any(|(start, end)| (*start..=*end).contains(&port))
        };
        let peers =
            json_path::sequence_or_empty(rule, "from", "NetworkPolicy/kxed-ingress rule peers")?;
        if ports == FABRIC_PORTS.map(|port| (port, port)) {
            contract(
                peers.len() == 1,
                "Fabric ingress must have one restricted peer selector",
            )?;
            contract(
                same_app(&peers[0], app),
                "Fabric ingress must only accept same-namespace kxed application Pods",
            )?;
            fabric = true;
        } else if covers(MANAGEMENT_PORT) {
            contract(
                ports == [(MANAGEMENT_PORT, MANAGEMENT_PORT)],
                "management port 9090 must have its own ingress rule",
            )?;
            contract(
                !peers.is_empty() && peers.iter().all(scraper_namespace),
                "management port 9090 must only accept namespaces labeled kxed.io/metrics-scraper=true",
            )?;
            management = true;
        } else {
            contract(
                !FABRIC_PORTS.into_iter().any(covers),
                "Fabric ports must not share an ingress rule with other ports",
            )?;
            if forwarded && covers(HTTP_PORT) {
                contract(
                    !peers.is_empty() && peers.iter().all(http_ingress_namespace),
                    "with trusted_proxy.policy=forwarded_headers port 8080 must only accept namespaces labeled kxed.io/http-ingress=true",
                )?;
            }
        }
    }
    contract(
        fabric,
        "NetworkPolicy must contain a Fabric-only ingress rule",
    )?;
    contract(
        management,
        "NetworkPolicy must contain a restricted management ingress rule",
    )
}

fn rule_ports(rule: &Value, policy: &str) -> Result<Vec<(i64, i64)>> {
    let label = format!("NetworkPolicy/{policy} rule ports");
    let mut ports = json_path::sequence_or_empty(rule, "ports", &label)?
        .iter()
        .map(|port| {
            let start = integer(port, &["port"])
                .ok_or_else(|| anyhow::anyhow!("NetworkPolicy/{policy} port must be an integer"))?;
            match json_path::at(port, &["endPort"]) {
                None => Ok((start, start)),
                Some(end) => end.as_i64().map(|end| (start, end)).ok_or_else(|| {
                    anyhow::anyhow!("NetworkPolicy/{policy} endPort must be an integer")
                }),
            }
        })
        .collect::<Result<Vec<_>>>()?;
    ports.sort();
    Ok(ports)
}

/// 只选中同一 namespace 里本应用 Pod 的 peer：不带 namespaceSelector 与 ipBlock。
fn same_app(peer: &Value, app: &str) -> bool {
    peer.get("namespaceSelector").is_none()
        && peer.get("ipBlock").is_none()
        && text(peer, &["podSelector", "matchLabels", APP_LABEL]) == Some(app)
}

fn scraper_namespace(peer: &Value) -> bool {
    labeled_namespace(peer, SCRAPER_LABEL)
}

/// 直连 Pod 的来源能自己写 X-Forwarded-For 最右项，信任该头时 8080 只能来自入口代理所在的 namespace。
fn http_ingress_namespace(peer: &Value) -> bool {
    labeled_namespace(peer, HTTP_INGRESS_LABEL)
}

fn labeled_namespace(peer: &Value, label: &str) -> bool {
    peer.get("podSelector").is_none()
        && peer.get("ipBlock").is_none()
        && text(peer, &["namespaceSelector", "matchLabels", label]) == Some("true")
}

fn trusts_forwarded_headers(documents: &[Value]) -> bool {
    json_path::resources(documents, "Deployment")
        .into_iter()
        .filter_map(|deployment| {
            json_path::at(deployment, &["spec", "template", "spec", "containers"])
        })
        .filter_map(Value::as_sequence)
        .flatten()
        .filter_map(|container| container.get("env").and_then(Value::as_sequence))
        .flatten()
        .any(|entry| {
            text(entry, &["name"]) == Some(TRUSTED_PROXY_KEY)
                && text(entry, &["value"]) == Some("forwarded_headers")
        })
}
