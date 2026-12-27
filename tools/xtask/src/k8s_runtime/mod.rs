//! Gateway API 与 Ingress overlay 在真实 kind 集群、真实 controller 上的全协议运行：app、split、两阶段 N=1 rollback 各跑一遍，步骤与判据见 `tests/deploy/README.md` 与 `deploy/k8s/README.md`。

pub(crate) mod cluster;
mod controllers;
mod traefik;
mod traefik_limits;

use anyhow::{Result, bail};
use cluster::Kind;

/// 一个入口方案在单节点 kind 集群里要走完的 overlay 序列与验证脚本。
struct Flow {
    name: &'static str,
    cluster: &'static str,
    script: &'static str,
    app: &'static str,
    split: &'static str,
    rollback: &'static str,
    /// controller 或 Envoy proxy Pod 所在的 namespace，`forwarded-headers` 按它的标签放行 8080。
    controller_namespace: &'static str,
}

const GATEWAY: Flow = Flow {
    name: "gateway",
    cluster: "kxed-runtime",
    script: "tests/deploy/gateway-api-runtime.sh",
    app: "deploy/k8s/gateway-api/app",
    split: "deploy/k8s/gateway-api/split",
    rollback: "deploy/k8s/rollback/gateway-api",
    controller_namespace: "envoy-gateway-system",
};

const INGRESS: Flow = Flow {
    name: "ingress",
    cluster: "kxed-ingress-runtime",
    script: "tests/deploy/ingress-runtime.sh",
    app: "deploy/k8s/ingress/app",
    split: "deploy/k8s/ingress/split",
    rollback: "deploy/k8s/rollback/ingress",
    controller_namespace: "traefik",
};

const USAGE: &str = "k8s-runtime [gateway|ingress|all]";

pub fn run_all() -> Result<()> {
    run(Vec::new())
}

pub fn run(args: Vec<String>) -> Result<()> {
    let flows: Vec<&Flow> = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        [] | ["all"] => vec![&GATEWAY, &INGRESS],
        ["gateway"] => vec![&GATEWAY],
        ["ingress"] => vec![&INGRESS],
        _ => bail!("usage: cargo xtask {USAGE}"),
    };
    println!("k8s-runtime: building {}", cluster::IMAGE);
    cluster::build_image()?;
    for flow in flows {
        run_flow(flow)?;
    }
    println!("PASS: k8s-runtime");
    Ok(())
}

fn run_flow(flow: &Flow) -> Result<()> {
    println!(
        "k8s-runtime: {} on kind cluster {}",
        flow.name, flow.cluster
    );
    let kind = Kind::create(flow.cluster)?;
    let result = stages(flow, &kind);
    if result.is_err() {
        kind.diagnostics(flow.controller_namespace);
    }
    drop(kind);
    result?;
    println!("PASS: k8s-runtime {}", flow.name);
    Ok(())
}

fn stages(flow: &Flow, kind: &Kind) -> Result<()> {
    kind.load_image()?;
    if flow.name == GATEWAY.name {
        controllers::envoy_gateway(kind)?;
    } else {
        controllers::traefik(kind)?;
    }
    kind.prepare_fixtures()?;

    kind.apply(flow.app)?;
    verify(flow, kind, true)?;

    kind.replace_workloads(&["deployment/kxed", "poddisruptionbudget/kxed"])?;
    kind.apply(flow.split)?;
    verify(flow, kind, false)?;

    kind.apply("deploy/k8s/rollback/stage-app")?;
    kind.rollout("deployment/kxed")?;
    kind.apply(flow.rollback)?;
    kind.script("tests/deploy/wait-app-endpoints.sh", false)?;
    kind.replace_workloads(&[
        "deployment/kxed-public",
        "deployment/kxed-background",
        "poddisruptionbudget/kxed-public",
        "poddisruptionbudget/kxed-background",
    ])?;
    verify(flow, kind, false)
}

/// 每个 overlay 都等 controller 吸收配置后跑一次全协议；`label_check` 只在第一步做，去标签后 HTTP 必须被拒，Ingress 的限流与 WebSocket 空闲实测也只在这一步跑，各占一次 256 个连接与 200 秒。
fn verify(flow: &Flow, kind: &Kind, label_check: bool) -> Result<()> {
    if flow.name == INGRESS.name {
        traefik::wait_configured(kind)?;
    }
    kind.script(flow.script, label_check)?;
    if flow.name == INGRESS.name && label_check {
        traefik_limits::check(kind)?;
    }
    Ok(())
}
