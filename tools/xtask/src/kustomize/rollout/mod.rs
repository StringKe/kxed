use super::helpers::{contract, display_name, integer, text};
use anyhow::Result;
use serde_yaml_ng::Value;

/// 滚动更新期间放置面必须保持一致，靠两条只依赖 manifest 数字的不变量成立：
/// quorum 严格大于滚动峰值节点数的一半，且一次 apply 并发滚动全部 Deployment 时活节点
/// 不低于 quorum。推导与边界（terminating Pod 仍在 gossip 里）见 `deploy/k8s/README.md`。
pub(crate) fn validate(deployments: &[&Value], overlay: &str) -> Result<()> {
    let mut plans = Vec::new();
    for deployment in deployments {
        plans.push(plan(deployment)?);
    }
    let Some(first) = plans.first() else {
        return Ok(());
    };
    contract(
        plans.iter().all(|plan| plan.quorum == first.quorum),
        format!("{overlay} must give every workload the same placement quorum"),
    )?;
    let quorum = first.quorum;
    let peak: i64 = plans.iter().map(|plan| plan.replicas + plan.surge).sum();
    contract(
        2 * quorum > peak,
        format!(
            "{overlay} allows {peak} live nodes during a rollout, which is not fewer than two \
             placement quorums of {quorum}; two disjoint groups could each elect an owner"
        ),
    )?;
    if quorum > 1 {
        let steady: i64 = plans.iter().map(|plan| plan.replicas).sum();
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
    Ok(Plan {
        replicas,
        surge,
        unavailable,
        quorum,
    })
}

fn step(deployment: &Value, key: &str, name: &str) -> Result<i64> {
    integer(deployment, &["spec", "strategy", "rollingUpdate", key]).ok_or_else(|| {
        anyhow::anyhow!("Deployment/{name} must express {key} as an absolute Pod count")
    })
}

pub(crate) fn quorum_of(deployment: &Value, name: &str) -> Result<i64> {
    let containers = super::helpers::first(
        deployment,
        &["spec", "template", "spec", "containers"],
        &format!("Deployment/{name} containers"),
    )?;
    let env = super::helpers::sequence(containers, &["env"], &format!("Deployment/{name} env"))?;
    let quorum = env
        .iter()
        .find(|entry| text(entry, &["name"]) == Some("KXED__FABRIC__PLACEMENT__QUORUM"))
        .and_then(|entry| text(entry, &["value"]))
        .and_then(|value| value.parse::<i64>().ok());
    quorum.ok_or_else(|| {
        anyhow::anyhow!("Deployment/{name} must declare an integer KXED__FABRIC__PLACEMENT__QUORUM")
    })
}

#[cfg(test)]
mod tests;
