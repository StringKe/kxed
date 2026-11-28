use super::cluster::Kind;
use crate::support::{self, registry};
use anyhow::Result;

const GATEWAY_API: &str = "v1.6.1";
const ENVOY_GATEWAY: &str = "v1.9.0";
const TRAEFIK_CHART: &str = "42.4.2";

/// 固定组合与 `deploy/k8s/README.md` 一致：先装 Gateway API v1.6 与 Envoy Gateway 的 CRD，再启动 Envoy Gateway；chart 的 `crds.enabled=false` 同时关掉两套 CRD，所以 CRD 必须单独装。
pub fn envoy_gateway(kind: &Kind) -> Result<()> {
    support::run(kind.kube().args([
        "apply",
        "-f",
        &format!(
            "https://github.com/kubernetes-sigs/gateway-api/releases/download/{GATEWAY_API}/standard-install.yaml"
        ),
    ]))?;
    support::run(kind.kube().args([
        "apply",
        "--server-side",
        "-f",
        &format!(
            "https://github.com/envoyproxy/gateway/releases/download/{ENVOY_GATEWAY}/envoy-gateway-crds.yaml"
        ),
    ]))?;
    let registry = registry::configured().unwrap_or_else(|| "docker.io".to_owned());
    support::run(kind.helm().args([
        "install",
        "eg",
        &format!("oci://{registry}/envoyproxy/gateway-helm"),
        "--version",
        ENVOY_GATEWAY,
        "--namespace",
        "envoy-gateway-system",
        "--create-namespace",
        "--set",
        "crds.enabled=false",
        "--set",
        &format!("global.imageRegistry={registry}"),
        "--wait",
        "--timeout",
        "300s",
    ]))?;
    support::run(kind.kube().args([
        "-n",
        "envoy-gateway-system",
        "rollout",
        "status",
        "deployment/envoy-gateway",
        "--timeout=180s",
    ]))
}

/// kind 没有 LoadBalancer 实现，Service 用 NodePort；Ingress status 地址写成节点地址，脚本据此确认 controller 接管了 Ingress。
pub fn traefik(kind: &Kind) -> Result<()> {
    let node = kind.node_address()?;
    let mut helm = kind.helm();
    helm.args([
        "install",
        "traefik",
        "traefik",
        "--repo",
        "https://traefik.github.io/charts",
        "--version",
        TRAEFIK_CHART,
        "--namespace",
        "traefik",
        "--create-namespace",
        "--set",
        "service.spec.type=NodePort",
        "--set",
        "api.insecure=true",
        "--set",
        "providers.kubernetesIngress.publishedService.enabled=false",
        "--set",
        &format!("providers.kubernetesIngress.ingressEndpoint.ip={node}"),
        "--wait",
        "--timeout",
        "300s",
    ]);
    if let Some(registry) = registry::configured() {
        helm.args([
            "--set",
            &format!("image.registry={registry}"),
            "--set",
            "image.repository=library/traefik",
        ]);
    }
    support::run(&mut helm)
}
