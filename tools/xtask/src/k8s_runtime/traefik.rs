use super::cluster::Kind;
use crate::support;
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::time::{Duration, Instant};

const CLIENT_LIMIT: &str = "kxed-kxed-client-limit@kubernetescrd";
const UPSTREAM: &str = "kxed-kxed-upstream@kubernetescrd";
const SERVICE: &str = "kxed-kxed-http-8080@kubernetes";
const WINDOW: Duration = Duration::from_secs(120);

/// Ingress 注解里的 CRD 引用只有被 controller 吸收才生效；引用写错时 Traefik 只在自己的配置里把对象标为 disabled，Ingress 仍然转发。
pub fn wait_configured(kind: &Kind) -> Result<()> {
    let deadline = Instant::now() + WINDOW;
    loop {
        match check(kind) {
            Ok(()) => {
                println!(
                    "PASS: Traefik enabled {CLIENT_LIMIT} on every kxed router and {UPSTREAM} on the kxed-http service"
                );
                return Ok(());
            }
            Err(error) if Instant::now() >= deadline => {
                return Err(error.context(format!(
                    "Traefik did not load the kxed CRDs within {WINDOW:?}"
                )));
            }
            Err(_) => std::thread::sleep(Duration::from_secs(2)),
        }
    }
}

fn api(kind: &Kind, resource: &str) -> Result<Vec<Value>> {
    let pod = support::output(kind.kube().args([
        "-n",
        "traefik",
        "get",
        "pod",
        "-l",
        "app.kubernetes.io/name=traefik",
        "-o",
        "jsonpath={.items[0].metadata.name}",
    ]))?;
    let pod = String::from_utf8(pod.stdout)?;
    let body = support::output(kind.kube().args([
        "get",
        "--raw",
        &format!("/api/v1/namespaces/traefik/pods/{pod}:8080/proxy/api/http/{resource}"),
    ]))?;
    serde_json::from_slice(&body.stdout)
        .with_context(|| format!("Traefik /api/http/{resource} is not a JSON array"))
}

fn named<'a>(items: &'a [Value], name: &str) -> Result<&'a Value> {
    items
        .iter()
        .find(|item| item["name"] == name)
        .with_context(|| format!("Traefik has no {name}"))
}

fn check(kind: &Kind) -> Result<()> {
    let middlewares = api(kind, "middlewares")?;
    let limit = named(&middlewares, CLIENT_LIMIT)?;
    ensure!(
        limit["status"] == "enabled"
            && limit["inFlightReq"]["amount"] == 256
            && limit["inFlightReq"]["sourceCriterion"]["ipStrategy"].is_object(),
        "{CLIENT_LIMIT} is not an enabled 256 per-IP inFlightReq: {limit}"
    );
    let services = api(kind, "services")?;
    let service = named(&services, SERVICE)?;
    ensure!(
        service["status"] == "enabled" && service["loadBalancer"]["serversTransport"] == UPSTREAM,
        "{SERVICE} does not use {UPSTREAM}: {service}"
    );
    let routers = api(kind, "routers")?;
    let kxed: Vec<&Value> = routers
        .iter()
        .filter(|router| {
            router["name"]
                .as_str()
                .is_some_and(|name| name.starts_with("kxed-kxed-http"))
        })
        .collect();
    if kxed.is_empty() {
        bail!("Traefik has no router for Ingress/kxed-http");
    }
    for router in kxed {
        ensure!(
            router["status"] == "enabled"
                && router["middlewares"] == serde_json::json!([CLIENT_LIMIT]),
            "router {} is not enabled with {CLIENT_LIMIT}: {router}",
            router["name"]
        );
    }
    Ok(())
}
