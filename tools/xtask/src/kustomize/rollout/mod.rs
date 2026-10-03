use super::helpers::{at, contract, display_name, integer, sequence_or_empty, text};
use anyhow::Result;
use serde_yaml_ng::{Mapping, Value};

const QUORUM_KEY: &str = "KXED__FABRIC__PLACEMENT__QUORUM";
const EXPECTED_KEY: &str = "KXED__FABRIC__PLACEMENT__EXPECTED_NODES";

/// 滚动更新期间放置面必须保持一致，靠两条只依赖 manifest 数字的不变量成立：
/// quorum 严格大于滚动峰值节点数的一半，且一次 apply 并发滚动全部 Deployment 时活节点
/// 不低于 quorum。推导与边界（terminating Pod 仍在 gossip 里）见 `deploy/k8s/README.md`。
pub(crate) fn validate(deployments: &[&Value], overlay: &str) -> Result<()> {
    let mut plans = Vec::new();
    for deployment in deployments {
        plans.push(plan(deployment)?);
        validate_spread(deployment)?;
    }
    let Some(first) = plans.first() else {
        return Ok(());
    };
    contract(
        plans.iter().all(|plan| plan.quorum == first.quorum),
        format!("{overlay} must give every workload the same placement quorum"),
    )?;
    let quorum = first.quorum;
    let steady: i64 = plans.iter().map(|plan| plan.replicas).sum();
    contract(
        plans.iter().all(|plan| plan.expected == steady),
        format!("{overlay} must set {EXPECTED_KEY} to its {steady} steady-state replicas on every workload"),
    )?;
    contract(
        2 * quorum > steady && steady >= quorum,
        format!("{overlay} placement quorum {quorum} must be a strict majority of its {steady} expected nodes"),
    )?;
    let peak: i64 = plans.iter().map(|plan| plan.replicas + plan.surge).sum();
    contract(
        2 * quorum > peak,
        format!(
            "{overlay} allows {peak} live nodes during a rollout, which is not fewer than two \
             placement quorums of {quorum}; two disjoint groups could each elect an owner"
        ),
    )?;
    if quorum > 1 {
        let unavailable: i64 = plans.iter().map(|plan| plan.unavailable).sum();
        contract(
            steady - unavailable >= quorum,
            format!(
                "{overlay} drops to {} live nodes while every workload rolls at once, below the \
                 placement quorum of {quorum}",
                steady - unavailable
            ),
        )?;
    }
    Ok(())
}

struct Plan {
    replicas: i64,
    surge: i64,
    unavailable: i64,
    quorum: i64,
    expected: i64,
}

fn plan(deployment: &Value) -> Result<Plan> {
    let name = display_name(deployment);
    contract(
        text(deployment, &["spec", "strategy", "type"]) == Some("RollingUpdate"),
        format!("Deployment/{name} must use a RollingUpdate strategy"),
    )?;
    let replicas = integer(deployment, &["spec", "replicas"]).ok_or_else(|| {
        anyhow::anyhow!("Deployment/{name} must declare an integer replica count")
    })?;
    let surge = step(deployment, "maxSurge", name)?;
    let unavailable = step(deployment, "maxUnavailable", name)?;
    contract(
        surge + unavailable >= 1,
        format!("Deployment/{name} cannot make rollout progress with maxSurge and maxUnavailable both zero"),
    )?;
    contract(
        unavailable <= replicas,
        format!("Deployment/{name} must not allow more unavailable Pods than replicas"),
    )?;
    let quorum = quorum_of(deployment, name)?;
    let expected = env_integer(deployment, name, EXPECTED_KEY)?;
    Ok(Plan {
        replicas,
        surge,
        unavailable,
        quorum,
        expected,
    })
}

/// 同一节点上的两个副本会随这个节点一起消失，PDB 只约束自愿驱逐；hostname 约束让一个节点故障至多带走一个副本。
fn validate_spread(deployment: &Value) -> Result<()> {
    let name = display_name(deployment);
    if integer(deployment, &["spec", "replicas"]).is_none_or(|replicas| replicas <= 1) {
        return Ok(());
    }
    let labels =
        at(deployment, &["spec", "template", "metadata", "labels"]).and_then(Value::as_mapping);
    let pod = at(deployment, &["spec", "template", "spec"]).unwrap_or(&Value::Null);
    let constraints = sequence_or_empty(
        pod,
        "topologySpreadConstraints",
        &format!("Deployment/{name} topologySpreadConstraints"),
    )?;
    let spread = constraints.iter().any(|constraint| {
        text(constraint, &["topologyKey"]) == Some("kubernetes.io/hostname")
            && text(constraint, &["whenUnsatisfiable"]) == Some("DoNotSchedule")
            && integer(constraint, &["maxSkew"]) == Some(1)
            && selects_own_pods(constraint, labels)
    });
    contract(
        spread,
        format!("Deployment/{name} runs several replicas and must spread them with a kubernetes.io/hostname, DoNotSchedule, maxSkew 1 constraint whose labelSelector matches its Pod labels"),
    )
}

fn selects_own_pods(constraint: &Value, labels: Option<&Mapping>) -> bool {
    let selector = at(constraint, &["labelSelector", "matchLabels"]).and_then(Value::as_mapping);
    match (selector, labels) {
        (Some(selector), Some(labels)) => {
            !selector.is_empty()
                && selector
                    .iter()
                    .all(|(key, value)| labels.get(key) == Some(value))
        }
        _ => false,
    }
}

fn step(deployment: &Value, key: &str, name: &str) -> Result<i64> {
    integer(deployment, &["spec", "strategy", "rollingUpdate", key]).ok_or_else(|| {
        anyhow::anyhow!("Deployment/{name} must express {key} as an absolute Pod count")
    })
}

pub(crate) fn quorum_of(deployment: &Value, name: &str) -> Result<i64> {
    env_integer(deployment, name, QUORUM_KEY)
}

fn env_integer(deployment: &Value, name: &str, key: &str) -> Result<i64> {
    let containers = super::helpers::first(
        deployment,
        &["spec", "template", "spec", "containers"],
        &format!("Deployment/{name} containers"),
    )?;
    let env = super::helpers::sequence(containers, &["env"], &format!("Deployment/{name} env"))?;
    let value = env
        .iter()
        .find(|entry| text(entry, &["name"]) == Some(key))
        .and_then(|entry| text(entry, &["value"]))
        .and_then(|value| value.parse::<i64>().ok());
    value.ok_or_else(|| anyhow::anyhow!("Deployment/{name} must declare an integer {key}"))
}

#[cfg(test)]
mod tests;
