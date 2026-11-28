use super::{contract, text};
use crate::support::config_layer::{process_local_surfaces, MESH_SECRETS, PROCESS_LOCAL_KEY};
use anyhow::Result;
use serde_json::{Map, Value};

pub(super) const MANAGEMENT_BIND: &str = "0.0.0.0:9090";
pub(super) const FABRIC_SECRET: &str = "/etc/kxed/environments/production/fabric.toml";

const MANAGEMENT_KEY: &str = "KXED__SERVER__MANAGEMENT__BIND";
const PROBE: &str = "http://127.0.0.1:9090/readyz";

/// 非回环 HTTP 绑定的进程不带 management 端口就拒绝启动，所以每个拓扑都把运维 endpoint 放到 9090 并只在 loopback 发布；N>1 拓扑另外要求 mesh 上的对端经挂载的 TOML secret 做 PSK 认证，写成环境变量就会落进仓库与进程表。
pub(super) fn validate(
    topology: &str,
    name: &str,
    service: &Value,
    env: &Map<String, Value>,
    clustered: bool,
) -> Result<()> {
    for key in MESH_SECRETS {
        contract(
            !env.contains_key(key),
            format!("{topology}/{name} must read the Fabric PSK from a mounted secret, not {key}"),
        )?;
    }
    contract(
        env.get(MANAGEMENT_KEY).and_then(Value::as_str) == Some(MANAGEMENT_BIND),
        format!("{topology}/{name} must bind the operations port to {MANAGEMENT_BIND}"),
    )?;
    contract(
        probes_management_port(service),
        format!("{topology}/{name} must probe readiness on the operations port"),
    )?;
    contract(
        published_management_ports(service).all(|host| host == "127.0.0.1"),
        format!("{topology}/{name} must keep the operations port on loopback"),
    )?;
    if !clustered {
        return Ok(());
    }
    contract(
        mounts_fabric_secret(service),
        format!("{topology}/{name} must mount the shared Fabric PSK at {FABRIC_SECRET}"),
    )?;
    validate_process_local_scope(topology, name, env)
}

/// 进程内 store 在 N>1 下每个进程各存一份；哪些实现面可以分裂取决于对外服务的进程数，因此按每个 service 是否写出显式取值独立判定，一个 service 声明了不能替另一个 service 声明。
fn validate_process_local_scope(
    topology: &str,
    name: &str,
    env: &Map<String, Value>,
) -> Result<()> {
    let Some(value) = env.get(PROCESS_LOCAL_KEY).and_then(Value::as_str) else {
        return contract(
            false,
            format!("{topology}/{name} joins a mesh and must declare {PROCESS_LOCAL_KEY}"),
        );
    };
    process_local_surfaces(value)
        .map(drop)
        .map_err(|error| anyhow::anyhow!("{topology}/{name}: {error}"))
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
