use super::json_path::{
    contract, display_name, integer, one, resource_names, resources, sequence, text,
};
use super::operations::MANAGEMENT_PORT;
use anyhow::Result;
use serde_norway::Value;

pub(crate) fn validate_public(documents: &[Value], overlay: &str) -> Result<()> {
    let expected_component = if overlay.contains("/split") {
        "public"
    } else {
        "app"
    };
    let listeners = [("kxed-tcp", 9443, "TCP"), ("kxed-udp", 9444, "UDP")];
    let public = if overlay == super::workloads::TEMPLATE {
        contract(
            listeners
                .iter()
                .all(|(name, ..)| !resource_names_include(documents, name)),
            format!("{overlay} must not carry the full-backend TCP and UDP Services"),
        )?;
        &listeners[..0]
    } else {
        &listeners[..]
    };
    for &(name, port, protocol) in [("kxed-http", 8080, "TCP")].iter().chain(public) {
        let service = one(documents, "Service", name)?;
        let actual = port_pairs(service, name)?;
        contract(
            actual == vec![(port, protocol)],
            format!("Service/{name} exposes the wrong protocol"),
        )?;
        contract(
            text(
                service,
                &["spec", "selector", "app.kubernetes.io/component"],
            ) == Some(expected_component),
            format!("Service/{name} must select public connection Pods"),
        )?;
    }
    Ok(())
}

/// Fabric 与运维端口都不能出现在任何 Service 上：Service 是 Ingress、Gateway 与
/// 云 LoadBalancer 唯一的后端来源，暴露在这里就等于暴露到公网入口。
pub(crate) fn validate_private_ports(documents: &[Value]) -> Result<()> {
    for service in resources(documents, "Service") {
        let name = display_name(service);
        if name == "kxed-mesh" {
            continue;
        }
        for (port, _) in port_pairs(service, name)? {
            contract(
                !matches!(port, 7900 | 7901 | MANAGEMENT_PORT),
                format!("Service/{name} must not expose Fabric or the operations port"),
            )?;
        }
        for entry in sequence(
            service,
            &["spec", "ports"],
            &format!("Service/{name} ports"),
        )? {
            contract(
                text(entry, &["targetPort"]) != Some("management"),
                format!("Service/{name} must not target the management container port"),
            )?;
        }
    }
    Ok(())
}

pub(crate) fn validate_pdbs(
    documents: &[Value],
    overlay: &str,
    expected_deployments: &[String],
) -> Result<()> {
    contract(
        resource_names(documents, "PodDisruptionBudget")? == expected_deployments,
        format!("{overlay} must have one PodDisruptionBudget per workload"),
    )?;
    let deployments = resources(documents, "Deployment");
    let required = match deployments.as_slice() {
        [only] => super::rollout::quorum_of(only, display_name(only))?,
        _ => 1,
    };
    for pdb in resources(documents, "PodDisruptionBudget") {
        contract(
            integer(pdb, &["spec", "minAvailable"]) == Some(required),
            format!(
                "PodDisruptionBudget/{} must retain {required} replica(s): the placement quorum for a single-workload overlay, one per workload otherwise",
                display_name(pdb)
            ),
        )?;
    }
    Ok(())
}

fn resource_names_include(documents: &[Value], name: &str) -> bool {
    resources(documents, "Service")
        .iter()
        .any(|service| display_name(service) == name)
}

fn port_pairs<'a>(service: &'a Value, name: &str) -> Result<Vec<(i64, &'a str)>> {
    sequence(
        service,
        &["spec", "ports"],
        &format!("Service/{name} ports"),
    )?
    .iter()
    .map(|item| {
        let port = integer(item, &["port"])
            .ok_or_else(|| anyhow::anyhow!("Service/{name} port must be an integer"))?;
        let protocol = text(item, &["protocol"])
            .ok_or_else(|| anyhow::anyhow!("Service/{name} protocol must be a string"))?;
        Ok((port, protocol))
    })
    .collect()
}
