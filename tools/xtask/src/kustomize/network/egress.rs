use super::super::json_path::{contract, one, sequence, text};
use super::{rule_ports, same_app, FABRIC_PORTS};
use anyhow::Result;
use serde_norway::Value;

const POLICY: &str = "kxed-egress";
const DNS_PORT: i64 = 53;
/// PostgreSQL、MySQL、TiDB 与 Redis/Valkey 的默认端口；目的地址由部署方的 Secret 决定，只能按端口放行。
const DATA_PORTS: [i64; 4] = [3306, 4000, 5432, 6379];

/// 选中 Egress 后未列出的出站一律拒绝，所以每条规则都必须写端口，且只放行 DNS、Fabric 与数据存储。
pub(super) fn validate(documents: &[Value]) -> Result<()> {
    let policy = one(documents, "NetworkPolicy", POLICY)?;
    let types = sequence(
        policy,
        &["spec", "policyTypes"],
        "NetworkPolicy/kxed-egress policyTypes",
    )?;
    contract(
        types.iter().any(|kind| kind.as_str() == Some("Egress")),
        "NetworkPolicy/kxed-egress must list Egress in policyTypes",
    )?;
    contract(
        text(
            policy,
            &[
                "spec",
                "podSelector",
                "matchLabels",
                "app.kubernetes.io/name",
            ],
        ) == Some(super::APP_NAME),
        "NetworkPolicy/kxed-egress must select the kxed application Pods",
    )?;
    let (mut dns, mut fabric) = (false, false);
    for rule in sequence(
        policy,
        &["spec", "egress"],
        "NetworkPolicy/kxed-egress egress",
    )? {
        let ports = rule_ports(rule, POLICY)?;
        contract(
            !ports.is_empty(),
            "every NetworkPolicy/kxed-egress rule must list ports; a rule without ports opens every port",
        )?;
        let covers = |port: i64| {
            ports
                .iter()
                .any(|(start, end)| (*start..=*end).contains(&port))
        };
        let peers = super::super::json_path::sequence_or_empty(
            rule,
            "to",
            "NetworkPolicy/kxed-egress rule peers",
        )?;
        if covers(DNS_PORT) {
            contract(
                ports.iter().all(|range| *range == (DNS_PORT, DNS_PORT)),
                "DNS egress must only open port 53",
            )?;
            contract(
                !peers.is_empty() && peers.iter().all(kube_system),
                "DNS egress must only reach the kube-system namespace",
            )?;
            dns = true;
        } else if FABRIC_PORTS.into_iter().any(covers) {
            contract(
                ports == FABRIC_PORTS.map(|port| (port, port)),
                "Fabric egress must have its own rule with exactly ports 7900 and 7901",
            )?;
            contract(
                peers.len() == 1 && same_app(&peers[0]),
                "Fabric egress must only reach same-namespace kxed application Pods",
            )?;
            fabric = true;
        } else {
            contract(
                ports
                    .iter()
                    .all(|(start, end)| start == end && DATA_PORTS.contains(start)),
                "NetworkPolicy/kxed-egress may only open DNS, Fabric and database or Redis ports",
            )?;
        }
    }
    contract(
        dns,
        "NetworkPolicy/kxed-egress must allow DNS to kube-system",
    )?;
    contract(
        fabric,
        "NetworkPolicy/kxed-egress must allow Fabric to the kxed application Pods",
    )
}

fn kube_system(peer: &Value) -> bool {
    peer.get("ipBlock").is_none()
        && text(
            peer,
            &[
                "namespaceSelector",
                "matchLabels",
                "kubernetes.io/metadata.name",
            ],
        ) == Some("kube-system")
}
