use super::{contract, text};
use anyhow::Result;
use serde_json::{Map, Value};

pub(super) const MANAGEMENT_BIND: &str = "0.0.0.0:9090";
pub(super) const FABRIC_SECRET: &str = "/etc/kxed/environments/production/fabric.toml";

const MANAGEMENT_KEY: &str = "KXED__SERVER__MANAGEMENT__BIND";
const PSK_KEY: &str = "KXED__FABRIC__PSK";
const PROBE: &str = "http://127.0.0.1:9090/readyz";
const PROCESS_LOCAL_KEYS: &[&str] = &[
    "KXED__CACHE__ALLOW_PROCESS_LOCAL_IN_CLUSTER",
    "KXED__SESSION__ALLOW_PROCESS_LOCAL_IN_CLUSTER",
];

/// 非回环 HTTP 绑定的进程不带 management 端口就拒绝启动，所以每个拓扑都把运维 endpoint
/// 放到 9090 并只在 loopback 发布。N>1 拓扑另外要求 mesh 上的对端经 PSK 认证，
/// PSK 只能来自挂载的 TOML secret，写成环境变量就会落进仓库与进程表。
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

/// 进程内 cache 与 session store 在 N>1 下每个进程各存一份。判据是「写出了显式取值」
/// 而不是取值本身：哪一种成立取决于有几个进程对外服务，只有部署方知道。
/// 这里按 service 判定，比按文件判定严格：一个 service 声明了不能替另一个 service 声明。
fn validate_process_local_scope(
    topology: &str,
    name: &str,
    env: &Map<String, Value>,
) -> Result<()> {
    for key in PROCESS_LOCAL_KEYS {
        let declared = matches!(
            env.get(*key).and_then(Value::as_str),
            Some("true") | Some("false")
        );
        contract(
            declared,
            format!("{topology}/{name} joins a mesh and must declare {key} as true or false"),
        )?;
    }
    Ok(())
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
