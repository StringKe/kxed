use super::helpers::{self, contract, integer, one, sequence, text};
use super::operations::MANAGEMENT_PORT;
use anyhow::Result;
use serde_yaml_ng::Value;

#[cfg(test)]
mod tests;

const FABRIC_PORTS: [i64; 2] = [7900, 7901];
const SCRAPER_LABEL: &str = "kxed.io/metrics-scraper";

pub(super) fn validate(documents: &[Value]) -> Result<()> {
    let policy = one(documents, "NetworkPolicy", "kxed-ingress")?;
    let ingress = sequence(
        policy,
        &["spec", "ingress"],
        "NetworkPolicy/kxed-ingress ingress",
    )?;
    let (mut fabric, mut management) = (false, false);
    for rule in ingress {
        let ports = rule_ports(rule)?;
        let peers =
            helpers::sequence_or_empty(rule, "from", "NetworkPolicy/kxed-ingress rule peers")?;
        if ports == FABRIC_PORTS {
            contract(
                peers.len() == 1,
                "Fabric ingress must have one restricted peer selector",
            )?;
            contract(
                text(
                    &peers[0],
                    &["podSelector", "matchLabels", "app.kubernetes.io/name"],
                ) == Some("kxed-full-backend"),
                "Fabric ingress must only accept same-namespace kxed application Pods",
            )?;
            fabric = true;
        } else if ports.contains(&MANAGEMENT_PORT) {
            contract(
                ports == [MANAGEMENT_PORT],
                "management port 9090 must have its own ingress rule",
            )?;
            contract(
                !peers.is_empty() && peers.iter().all(scraper_namespace),
                "management port 9090 must only accept namespaces labeled kxed.io/metrics-scraper=true",
            )?;
            management = true;
        } else {
            contract(
                !ports.iter().any(|port| FABRIC_PORTS.contains(port)),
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

fn rule_ports(rule: &Value) -> Result<Vec<i64>> {
    let mut ports =
        helpers::sequence_or_empty(rule, "ports", "NetworkPolicy/kxed-ingress rule ports")?
            .iter()
            .map(|port| {
                integer(port, &["port"]).ok_or_else(|| {
                    anyhow::anyhow!("NetworkPolicy/kxed-ingress port must be an integer")
                })
            })
            .collect::<Result<Vec<_>>>()?;
    ports.sort();
    Ok(ports)
}

fn scraper_namespace(peer: &Value) -> bool {
    peer.get("podSelector").is_none()
        && peer.get("ipBlock").is_none()
        && text(peer, &["namespaceSelector", "matchLabels", SCRAPER_LABEL]) == Some("true")
}
