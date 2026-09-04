use super::{contract, text};
use anyhow::Result;
use serde_json::{Map, Value};

pub(super) const MANAGEMENT_BIND: &str = "0.0.0.0:9090";
pub(super) const FABRIC_SECRET: &str = "/run/kxed-config/fabric.toml";

const MANAGEMENT_KEY: &str = "KXED__SERVER__MANAGEMENT__BIND";
const PSK_KEY: &str = "KXED__FABRIC__PSK";
const PROBE: &str = "http://127.0.0.1:9090/readyz";

/// N>1 拓扑必须同时做到两件事：mesh 上的对端经 PSK 认证，运维 endpoint 离开公网
/// 业务端口。PSK 只能来自挂载的 TOML secret，写成环境变量就会落进仓库与进程表。
pub(super) fn validate(
    topology: &str,
    name: &str,
    service: &Value,
    env: &Map<String, Value>,
    clustered: bool,
) -> Result<()> {
    contract(
        !env.contains_key(PSK_KEY),
        format!("{topology}/{name} must read the Fabric PSK from a mounted secret, not {PSK_KEY}"),
    )?;
    if !clustered {
        return contract(
            !env.contains_key(MANAGEMENT_KEY),
            format!("{topology}/{name} has no separate mesh to isolate operations from"),
        );
    }
    contract(
        env.get(MANAGEMENT_KEY).and_then(Value::as_str) == Some(MANAGEMENT_BIND),
        format!("{topology}/{name} must bind the operations port to {MANAGEMENT_BIND}"),
    )?;
    contract(
        mounts_fabric_secret(service),
        format!("{topology}/{name} must mount the shared Fabric PSK at {FABRIC_SECRET}"),
    )?;
    contract(
        probes_management_port(service),
        format!("{topology}/{name} must probe readiness on the operations port"),
    )?;
    contract(
        published_management_ports(service).all(|host| host == "127.0.0.1"),
        format!("{topology}/{name} must keep the operations port on loopback"),
    )
}

fn mounts_fabric_secret(service: &Value) -> bool {
    service
        .get("secrets")
        .and_then(Value::as_array)
        .is_some_and(|items| {
            items
                .iter()
                .any(|item| text(item, "target") == Some(FABRIC_SECRET))
        })
}

fn probes_management_port(service: &Value) -> bool {
    service
        .get("healthcheck")
        .and_then(|check| check.get("test"))
        .and_then(Value::as_array)
        .is_some_and(|items| items.iter().any(|item| item.as_str() == Some(PROBE)))
}

fn published_management_ports(service: &Value) -> impl Iterator<Item = &str> {
    service
        .get("ports")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|port| port.get("target").and_then(Value::as_i64) == Some(9090))
        .map(|port| text(port, "host_ip").unwrap_or_default())
}
