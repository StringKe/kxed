use super::helpers::{
    boolean, contract, display_name, first, integer, keyed_by, one, resource_names, resources,
    sequence, text,
};
use anyhow::Result;
use serde_yaml::Value;

pub(crate) fn validate(documents: &[Value], overlay: &str) -> Result<()> {
    let deployments = resources(documents, "Deployment");
    let rollback = overlay.starts_with("deploy/k8s/rollback");
    let staged_rollback = overlay.ends_with("rollback/stage-app");
    for deployment in &deployments {
        validate_deployment(deployment, rollback)?;
    }

    let expected = expected_deployments(overlay);
    contract(
        resource_names(documents, "Deployment")? == sorted(&expected),
        format!("{overlay} has the wrong workload set"),
    )?;

    if overlay != "deploy/k8s/base" && !staged_rollback {
        validate_public_services(documents, overlay)?;
    }
    if overlay != "deploy/k8s/base" {
        validate_pdbs(documents, overlay, &expected)?;
    }
    Ok(())
}

fn validate_deployment(deployment: &Value, rollback: bool) -> Result<()> {
    let name = display_name(deployment);
    let component = text(
        deployment,
        &["metadata", "labels", "app.kubernetes.io/component"],
    );
    let template = super::helpers::at(deployment, &["spec", "template"]).unwrap_or(&Value::Null);
    let pod = super::helpers::at(template, &["spec"]).unwrap_or(&Value::Null);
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

    contract(
        integer(
            deployment,
            &["spec", "strategy", "rollingUpdate", "maxUnavailable"],
        ) == Some(0),
        format!("Deployment/{name} must keep maxUnavailable at 0"),
    )?;
    contract(
        integer(pod, &["terminationGracePeriodSeconds"]) == Some(20),
        format!("Deployment/{name} must preserve the 20 second shutdown window"),
    )?;
    contract(
        boolean(pod, &["automountServiceAccountToken"]) == Some(false),
        format!("Deployment/{name} must not mount a Kubernetes API token"),
    )?;
    contract(
        boolean(pod, &["securityContext", "runAsNonRoot"]) == Some(true),
        format!("Deployment/{name} must run as non-root"),
    )?;
    contract(
        text(pod, &["securityContext", "seccompProfile", "type"]) == Some("RuntimeDefault"),
        format!("Deployment/{name} must use RuntimeDefault seccomp"),
    )?;
    validate_container_security(container, name)?;
    validate_image(container, name)?;
    validate_environment(&env, component, name, rollback)?;
    if rollback {
        contract(
            integer(deployment, &["spec", "replicas"]) == Some(1),
            format!("rollback Deployment/{name} must run exactly one replica"),
        )?;
    }
    validate_probes(container, name)?;
    validate_metrics_annotations(template, name)?;
    validate_public_bindings(&env, &port_names, component, name)?;
    Ok(())
}

fn validate_image(container: &Value, name: &str) -> Result<()> {
    let image = text(container, &["image"]).unwrap_or_default();
    let immutable = image.rsplit_once("@sha256:").is_some_and(|(name, digest)| {
        !name.is_empty()
            && digest.len() == 64
            && digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    });
    contract(
        image == "kxed-full-backend:local" || immutable,
        format!("Deployment/{name} must use the local image or an immutable sha256 digest"),
    )
}

fn validate_metrics_annotations(template: &Value, name: &str) -> Result<()> {
    let annotation = |key| text(template, &["metadata", "annotations", key]);
    contract(
        annotation("prometheus.io/scrape") == Some("true")
            && annotation("prometheus.io/path") == Some("/metrics")
            && annotation("prometheus.io/port") == Some("8080"),
        format!("Deployment/{name} must declare the private Pod metrics scrape contract"),
    )
}

fn validate_container_security(container: &Value, name: &str) -> Result<()> {
    contract(
        boolean(container, &["securityContext", "allowPrivilegeEscalation"]) == Some(false),
        format!("Deployment/{name} must disable privilege escalation"),
    )?;
    contract(
        boolean(container, &["securityContext", "readOnlyRootFilesystem"]) == Some(true),
        format!("Deployment/{name} must use a read-only root filesystem"),
    )?;
    let dropped = sequence(
        container,
        &["securityContext", "capabilities", "drop"],
        &format!("Deployment/{name} dropped capabilities"),
    )?;
    contract(
        dropped.len() == 1 && dropped[0].as_str() == Some("ALL"),
        format!("Deployment/{name} must drop every Linux capability"),
    )
}

fn validate_environment(
    env: &std::collections::HashMap<&str, &Value>,
    component: Option<&str>,
    name: &str,
    rollback: bool,
) -> Result<()> {
    let env_text = |key, path: &[&str]| env.get(key).and_then(|entry| text(entry, path));
    contract(
        env.keys().all(|key| {
            (*key == "KXED_ENV" || key.starts_with("KXED__"))
                && !key.ends_with("_FILE")
                && !key.contains("ROLE")
        }),
        format!("Deployment/{name} must only use the unified kxed config environment"),
    )?;
    contract(
        env_text("KXED_ENV", &["value"]) == Some("production"),
        format!("Deployment/{name} must select the production config environment"),
    )?;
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
    let quorum = env_text("KXED__FABRIC__PLACEMENT__QUORUM", &["value"])
        .and_then(|value| value.parse::<u16>().ok());
    contract(
        if rollback {
            quorum == Some(1)
        } else {
            quorum.is_some_and(|quorum| quorum >= 2)
        },
        format!("Deployment/{name} must declare a placement quorum matching its seed contract"),
    )?;
    validate_capabilities(env, component, name)
}

fn validate_capabilities(
    env: &std::collections::HashMap<&str, &Value>,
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

fn validate_probes(container: &Value, name: &str) -> Result<()> {
    let actual = [
        text(container, &["startupProbe", "httpGet", "path"]),
        text(container, &["readinessProbe", "httpGet", "path"]),
        text(container, &["livenessProbe", "httpGet", "path"]),
    ];
    contract(
        actual == [Some("/healthz"), Some("/readyz"), Some("/healthz")],
        format!("Deployment/{name} must expose the complete probe contract"),
    )
}

fn validate_public_bindings(
    env: &std::collections::HashMap<&str, &Value>,
    port_names: &[&str],
    component: Option<&str>,
    name: &str,
) -> Result<()> {
    contract(
        env.get("KXED__SERVER__HTTP__BIND")
            .and_then(|entry| text(entry, &["value"]))
            == Some("0.0.0.0:8080")
            && port_names.contains(&"http"),
        format!("Deployment/{name} must retain the operations HTTP listener"),
    )?;
    if component == Some("background") {
        contract(
            !env.contains_key("KXED__SERVER__TCP__BIND")
                && !env.contains_key("KXED__SERVER__UDP__BIND"),
            "background workload must not configure public TCP or UDP",
        )?;
        contract(
            !port_names
                .iter()
                .any(|port| matches!(*port, "business-tcp" | "business-udp")),
            "background workload must not declare public TCP or UDP ports",
        )?;
    } else {
        contract(
            env.get("KXED__SERVER__TCP__BIND")
                .and_then(|entry| text(entry, &["value"]))
                == Some("0.0.0.0:9443"),
            format!("Deployment/{name} must expose business TCP"),
        )?;
        contract(
            env.get("KXED__SERVER__UDP__BIND")
                .and_then(|entry| text(entry, &["value"]))
                == Some("0.0.0.0:9444"),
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

fn validate_public_services(documents: &[Value], overlay: &str) -> Result<()> {
    let expected_component = if overlay.contains("/split") {
        "public"
    } else {
        "app"
    };
    for (name, port, protocol) in [
        ("kxed-http", 8080, "TCP"),
        ("kxed-tcp", 9443, "TCP"),
        ("kxed-udp", 9444, "UDP"),
    ] {
        let service = one(documents, "Service", name)?;
        let actual = sequence(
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
        .collect::<Result<Vec<_>>>()?;
        contract(
            actual == vec![(port, protocol)],
            format!("Service/{name} exposes the wrong protocol"),
        )?;
        contract(
            actual.iter().all(|(port, _)| !matches!(*port, 7900 | 7901)),
            format!("Service/{name} must not expose Fabric"),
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

fn validate_pdbs(documents: &[Value], overlay: &str, expected_deployments: &[&str]) -> Result<()> {
    contract(
        resource_names(documents, "PodDisruptionBudget")? == sorted(expected_deployments),
        format!("{overlay} must have one PodDisruptionBudget per workload"),
    )?;
    for pdb in resources(documents, "PodDisruptionBudget") {
        contract(
            integer(pdb, &["spec", "minAvailable"]) == Some(1),
            format!(
                "PodDisruptionBudget/{} must retain one replica",
                display_name(pdb)
            ),
        )?;
    }
    Ok(())
}
