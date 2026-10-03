use super::helpers::{self, contract, integer, one, sequence, text};
use super::operations::MANAGEMENT_PORT;
use anyhow::Result;
use serde_yaml_ng::Value;

mod egress;
#[cfg(test)]
mod tests;

const FABRIC_PORTS: [i64; 2] = [7900, 7901];
const SCRAPER_LABEL: &str = "kxed.io/metrics-scraper";
const APP_NAME: &str = "kxed-full-backend";

pub(super) fn validate(documents: &[Value]) -> Result<()> {
    validate_ingress(documents)?;
    egress::validate(documents)
}

fn validate_ingress(documents: &[Value]) -> Result<()> {
    let policy = one(documents, "NetworkPolicy", "kxed-ingress")?;
    let ingress = sequence(
        policy,
        &["spec", "ingress"],
        "NetworkPolicy/kxed-ingress ingress",
    )?;
    let (mut fabric, mut management) = (false, false);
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
            helpers::sequence_or_empty(rule, "from", "NetworkPolicy/kxed-ingress rule peers")?;
        if ports == FABRIC_PORTS.map(|port| (port, port)) {
            contract(
                peers.len() == 1,
                "Fabric ingress must have one restricted peer selector",
            )?;
            contract(
                same_app(&peers[0]),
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
    let mut ports = helpers::sequence_or_empty(rule, "ports", &label)?
        .iter()
        .map(|port| {
            let start = integer(port, &["port"])
                .ok_or_else(|| anyhow::anyhow!("NetworkPolicy/{policy} port must be an integer"))?;
            match helpers::at(port, &["endPort"]) {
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
fn same_app(peer: &Value) -> bool {
    peer.get("namespaceSelector").is_none()
        && peer.get("ipBlock").is_none()
        && text(
            peer,
            &["podSelector", "matchLabels", "app.kubernetes.io/name"],
        ) == Some(APP_NAME)
}

fn scraper_namespace(peer: &Value) -> bool {
    peer.get("podSelector").is_none()
        && peer.get("ipBlock").is_none()
        && text(peer, &["namespaceSelector", "matchLabels", SCRAPER_LABEL]) == Some("true")
}
