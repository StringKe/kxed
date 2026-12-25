use super::json_path::{
    contract, display_name, first, integer, keyed_by, resource_names, resources, sequence, text,
};
use super::rollout::{EXPECTED_KEY, QUORUM_KEY, effective_quorum};
use super::{hardening, operations, rollout, services};
use crate::support::config_layer::{
    PROCESS_LOCAL_KEY, SECRET_DIR, process_local_surfaces, shadows_config_base,
};
use anyhow::Result;
use serde_norway::Value;
use std::collections::HashMap;

const TCP_MAIN: &str = "KXED__SERVER__TCP__LISTENERS__MAIN__BIND";
const UDP_MAIN: &str = "KXED__SERVER__UDP__LISTENERS__MAIN__BIND";
const RETIRED_TCP: &str = "KXED__SERVER__TCP__BIND";
const RETIRED_UDP: &str = "KXED__SERVER__UDP__BIND";
const TRUSTED_PROXY_KEY: &str = "KXED__SECURITY__TRUSTED_PROXY__POLICY";
const EXEMPT_KEY: &str = "KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES";
const SESSION_SECURE: &str = "KXED__SESSION__COOKIE__SECURE";
pub(crate) const TEMPLATE: &str = "deploy/k8s/template";

/// 通用基座不带任何 full-backend 专属项，自有应用引用它时不需要删除型 patch。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    Template,
    FullBackend,
}

#[cfg(test)]
mod tests;

pub(crate) fn validate(documents: &[Value], overlay: &str) -> Result<()> {
    let deployments = resources(documents, "Deployment");
    let rollback = overlay.starts_with("deploy/k8s/rollback");
    let staged_rollback = overlay.ends_with("rollback/stage-app");
    let behind_proxy = overlay
        .split('/')
        .any(|part| matches!(part, "ingress" | "gateway-api"));
    let shape = if overlay == TEMPLATE {
        Shape::Template
    } else {
        Shape::FullBackend
    };
    for deployment in &deployments {
        validate_deployment(deployment, rollback, behind_proxy, shape)?;
    }
    rollout::validate(&deployments, overlay)?;

    let expected = sorted(&expected_deployments(overlay));
    contract(
        resource_names(documents, "Deployment")? == expected,
        format!("{overlay} has the wrong workload set"),
    )?;

    services::validate_private_ports(documents)?;
    if overlay != "deploy/k8s/base" && !staged_rollback {
        services::validate_public(documents, overlay)?;
    }
    if overlay != "deploy/k8s/base" {
        services::validate_pdbs(documents, overlay, &expected)?;
    }
    Ok(())
}

fn validate_deployment(
    deployment: &Value,
    rollback: bool,
    behind_proxy: bool,
    shape: Shape,
) -> Result<()> {
    let clustered = !rollback;
    let name = display_name(deployment);
    let component = text(
        deployment,
        &["metadata", "labels", "app.kubernetes.io/component"],
    );
    let template = super::json_path::at(deployment, &["spec", "template"]).unwrap_or(&Value::Null);
    let pod = super::json_path::at(template, &["spec"]).unwrap_or(&Value::Null);
    let container = first(
        pod,
        &["containers"],
        &format!("Deployment/{name} containers"),
    )?;
    let env = keyed_by(
        sequence(container, &["env"], &format!("Deployment/{name} env"))?,
        "name",
        &format!("Deployment/{name} env"),
    )?;
    let ports = sequence(container, &["ports"], &format!("Deployment/{name} ports"))?;
    let port_names = ports
        .iter()
        .map(|port| {
            text(port, &["name"])
                .ok_or_else(|| anyhow::anyhow!("Deployment/{name} port must have a name"))
        })
        .collect::<Result<Vec<_>>>()?;

    hardening::validate_pod_security(pod, name)?;
    hardening::validate_shutdown_window(pod, container, name)?;
    hardening::validate_container_security(container, name)?;
    hardening::validate_image(container, name)?;
    validate_environment(&env, component, name, rollback, shape)?;
    validate_config_layer(container, pod, &env, name)?;
    if rollback {
        contract(
            integer(deployment, &["spec", "replicas"]) == Some(1),
            format!("rollback Deployment/{name} must run exactly one replica"),
        )?;
    }
    if clustered {
        operations::require_cluster_authentication(&env, name)?;
    }
    operations::validate(container, template, &env, &port_names, name)?;
    validate_public_bindings(&env, &port_names, component, name, shape)?;
    validate_ingress_trust(&env, component, behind_proxy, clustered, name, shape)
}

/// 经 Ingress 或 Gateway 进入的公网 HTTP 按代理追加的客户端地址限流，其余按连接对端；公网绑定缺声明时进程拒绝启动。通用基座不写 policy，由应用自己的 component 按拓扑写。mesh 成员必须显式承认哪些实现面按进程分裂，拼错的名字在进程里启动失败。
fn validate_ingress_trust(
    env: &HashMap<&str, &Value>,
    component: Option<&str>,
    behind_proxy: bool,
    clustered: bool,
    name: &str,
    shape: Shape,
) -> Result<()> {
    let value = |key| env.get(key).and_then(|entry| text(entry, &["value"]));
    let policy = if behind_proxy && component != Some("background") {
        "forwarded_headers"
    } else {
        "peer"
    };
    contract(
        shape == Shape::Template || value(TRUSTED_PROXY_KEY) == Some(policy),
        format!("Deployment/{name} must set {TRUSTED_PROXY_KEY}={policy}"),
    )?;
    contract(
        policy == "peer" || value(EXEMPT_KEY).is_some_and(|sources| !sources.trim().is_empty()),
        format!(
            "Deployment/{name} must set {EXEMPT_KEY} to the proxy network; otherwise every client behind the proxy shares one per-source connection quota"
        ),
    )?;
    match value(PROCESS_LOCAL_KEY) {
        Some(surfaces) => process_local_surfaces(surfaces)
            .map(drop)
            .map_err(|error| anyhow::anyhow!("Deployment/{name}: {error}")),
        None => contract(
            !clustered,
            format!("Deployment/{name} joins a mesh and must declare {PROCESS_LOCAL_KEY}"),
        ),
    }
}

const SECRET_NAME: &str = "kxed-resources";

fn validate_config_layer(
    container: &Value,
    pod: &Value,
    env: &HashMap<&str, &Value>,
    name: &str,
) -> Result<()> {
    contract(
        super::json_path::at(container, &["envFrom"]).is_none(),
        format!(
            "Deployment/{name} must declare every environment variable in env instead of envFrom"
        ),
    )?;
    let mounts = super::json_path::sequence_or_empty(container, "volumeMounts", name)?;
    let shadows_base = mounts
        .iter()
        .any(|mount| text(mount, &["mountPath"]).is_some_and(shadows_config_base));
    let secret_volumes = mounts
        .iter()
        .filter(|mount| text(mount, &["mountPath"]) == Some(SECRET_DIR))
        .map(|mount| text(mount, &["name"]))
        .collect::<Vec<_>>();
    let volumes = super::json_path::sequence_or_empty(pod, "volumes", name)?;
    let from_secret = matches!(secret_volumes.as_slice(), [Some(volume)] if volumes.iter().any(|entry| {
        text(entry, &["name"]) == Some(volume) && text(entry, &["secret", "secretName"]) == Some(SECRET_NAME)
    }));
    contract(
        !env.contains_key("KXED_CONFIG_DIR") && !shadows_base && from_secret,
        format!(
            "Deployment/{name} must keep the image config base layer and mount Secret {SECRET_NAME} at {SECRET_DIR}"
        ),
    )
}

fn validate_environment(
    env: &HashMap<&str, &Value>,
    component: Option<&str>,
    name: &str,
    rollback: bool,
    shape: Shape,
) -> Result<()> {
    let env_text = |key, path: &[&str]| env.get(key).and_then(|entry| text(entry, path));
    contract(
        env.keys().all(|key| {
            (*key == "KXED_ENV" || *key == "KXED_CONFIG_DIR" || key.starts_with("KXED__"))
                && !key.ends_with("_FILE")
                && !key.contains("ROLE")
        }),
        format!("Deployment/{name} must only use the unified kxed config environment"),
    )?;
    contract(
        env_text("KXED_ENV", &["value"]) == Some("production"),
        format!("Deployment/{name} must select the production config environment"),
    )?;
    match shape {
        Shape::FullBackend => contract(
            env_text(SESSION_SECURE, &["value"]) == Some("true"),
            format!(
                "Deployment/{name} must set {SESSION_SECURE} to \"true\"; the resources Secret shadows the image's production session.toml"
            ),
        )?,
        Shape::Template => contract(
            !env.contains_key(SESSION_SECURE) && !env.contains_key(TRUSTED_PROXY_KEY),
            format!(
                "Deployment/{name} in the template must not set {SESSION_SECURE} or {TRUSTED_PROXY_KEY}; applications without SessionPlugin or SecurityPlugin would fail the config check"
            ),
        )?,
    }
    operations::validate_shared_backends(env, name, shape == Shape::FullBackend)?;
    contract(
        env_text(
            "KXED__FABRIC__POD_IP",
            &["valueFrom", "fieldRef", "fieldPath"],
        ) == Some("status.podIP"),
        format!("Deployment/{name} must advertise through POD_IP"),
    )?;
    contract(
        env_text("KXED__FABRIC__CLUSTER__BIND", &["value"]) == Some("0.0.0.0:7900"),
        format!("Deployment/{name} must listen for private Fabric TCP"),
    )?;
    contract(
        env_text("KXED__FABRIC__GOSSIP__BIND", &["value"]) == Some("0.0.0.0:7901"),
        format!("Deployment/{name} must listen for private gossip UDP"),
    )?;
    let expected_seed = if rollback {
        ""
    } else {
        "kxed-mesh.kxed.svc.cluster.local:7901"
    };
    contract(
        env_text("KXED__FABRIC__SEEDS", &["value"]) == Some(expected_seed),
        format!("Deployment/{name} must use the selected mesh seed contract"),
    )?;
    let quorum = effective_quorum(
        !expected_seed.is_empty(),
        env_text(QUORUM_KEY, &["value"]),
        env_text(EXPECTED_KEY, &["value"]),
    );
    contract(
        if rollback {
            quorum == Ok(1)
        } else {
            quorum.is_ok_and(|quorum| quorum >= 2)
        },
        format!(
            "Deployment/{name} must derive a placement quorum matching its seed contract from {EXPECTED_KEY}"
        ),
    )?;
    validate_capabilities(env, component, name)
}

fn validate_capabilities(
    env: &HashMap<&str, &Value>,
    component: Option<&str>,
    name: &str,
) -> Result<()> {
    let value = |key| env.get(key).and_then(|entry| text(entry, &["value"]));
    let actual = (
        value("KXED__SERVER__PUBLIC__ENABLED"),
        value("KXED__TASKS__EXECUTION__ENABLED"),
        value("KXED__TASKS__SCHEDULING__ENABLED"),
    );
    let expected = match component {
        Some("app") => (None, None, None),
        Some("public") => (Some("true"), Some("false"), Some("false")),
        Some("background") => (Some("false"), Some("true"), Some("true")),
        _ => return contract(false, format!("Deployment/{name} has an unknown component")),
    };
    contract(
        actual == expected,
        format!("Deployment/{name} has the wrong capability switches"),
    )
}

fn validate_public_bindings(
    env: &HashMap<&str, &Value>,
    port_names: &[&str],
    component: Option<&str>,
    name: &str,
    shape: Shape,
) -> Result<()> {
    let http_bind = env
        .get("KXED__SERVER__HTTP__BIND")
        .and_then(|entry| text(entry, &["value"]));
    let background = component == Some("background");
    if background {
        contract(
            http_bind == Some("127.0.0.1:8080") && !port_names.contains(&"http"),
            "background workload must keep its operations-only HTTP listener on loopback",
        )?;
    } else {
        contract(
            http_bind == Some("0.0.0.0:8080") && port_names.contains(&"http"),
            format!("Deployment/{name} must retain the operations HTTP listener"),
        )?;
    }
    if background || shape == Shape::Template {
        contract(
            [TCP_MAIN, UDP_MAIN, RETIRED_TCP, RETIRED_UDP]
                .iter()
                .all(|key| !env.contains_key(key))
                && !port_names
                    .iter()
                    .any(|port| matches!(*port, "business-tcp" | "business-udp")),
            format!("Deployment/{name} must not configure public TCP or UDP listeners or ports"),
        )?;
    } else {
        contract(
            !env.contains_key(RETIRED_TCP) && !env.contains_key(RETIRED_UDP),
            format!(
                "Deployment/{name} must bind the named main listeners instead of {RETIRED_TCP} and {RETIRED_UDP}"
            ),
        )?;
        contract(
            env.get(TCP_MAIN).and_then(|entry| text(entry, &["value"])) == Some("0.0.0.0:9443"),
            format!("Deployment/{name} must expose business TCP"),
        )?;
        contract(
            env.get(UDP_MAIN).and_then(|entry| text(entry, &["value"])) == Some("0.0.0.0:9444"),
            format!("Deployment/{name} must expose business UDP"),
        )?;
    }
    Ok(())
}

fn expected_deployments(overlay: &str) -> Vec<&'static str> {
    if overlay.contains("/split") {
        vec!["kxed-background", "kxed-public"]
    } else if overlay == "deploy/k8s/base" {
        vec![]
    } else {
        vec!["kxed"]
    }
}

fn sorted(values: &[&str]) -> Vec<String> {
    let mut result: Vec<_> = values.iter().map(|value| (*value).to_owned()).collect();
    result.sort();
    result
}
