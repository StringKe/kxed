#[cfg(test)]
mod tests;

use crate::docs_check::env_names::BOOTSTRAP;
use crate::kustomize::rollout::{EXPECTED_KEY, QUORUM_KEY, effective_quorum};
use crate::support;
use crate::support::config_layer::{MESH_SECRETS, PROCESS_LOCAL_KEY, RUNTIME_SECRETS};
use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;
use std::fs;

type Environment = BTreeMap<String, String>;

const TCP_MAIN: &str = "KXED__SERVER__TCP__LISTENERS__MAIN__BIND";
const UDP_MAIN: &str = "KXED__SERVER__UDP__LISTENERS__MAIN__BIND";

#[derive(Clone, Copy)]
enum Network {
    Local,
    Distributed,
}

#[derive(Clone, Copy)]
enum Workload {
    App,
    Public,
    Background,
}

#[derive(Clone, Copy)]
enum Listener {
    Nginx,
    Caddy,
    None,
}

struct Preset {
    file: &'static str,
    network: Network,
    workload: Workload,
    listener: Listener,
}

const PRESETS: &[Preset] = &[
    Preset {
        file: "kxed-n1-nginx.env",
        network: Network::Local,
        workload: Workload::App,
        listener: Listener::Nginx,
    },
    Preset {
        file: "kxed-n1-caddy.env",
        network: Network::Local,
        workload: Workload::App,
        listener: Listener::Caddy,
    },
    Preset {
        file: "kxed-nginx.env",
        network: Network::Distributed,
        workload: Workload::App,
        listener: Listener::Nginx,
    },
    Preset {
        file: "kxed-caddy.env",
        network: Network::Distributed,
        workload: Workload::App,
        listener: Listener::Caddy,
    },
    Preset {
        file: "kxed-public-nginx.env",
        network: Network::Distributed,
        workload: Workload::Public,
        listener: Listener::Nginx,
    },
    Preset {
        file: "kxed-public-caddy.env",
        network: Network::Distributed,
        workload: Workload::Public,
        listener: Listener::Caddy,
    },
    Preset {
        file: "kxed-background.env",
        network: Network::Distributed,
        workload: Workload::Background,
        listener: Listener::None,
    },
];

pub fn run() -> Result<()> {
    let root = support::workspace_root().join("deploy/ec2");
    for preset in PRESETS {
        let path = root.join(preset.file);
        let source = fs::read_to_string(&path)
            .with_context(|| format!("could not read {}", path.display()))?;
        let env = parse(&source).with_context(|| preset.file.to_owned())?;
        validate(&env, preset).with_context(|| preset.file.to_owned())?;
        println!(
            "PASS: {} satisfies the EC2 environment contract",
            preset.file
        );
    }
    Ok(())
}

fn parse(source: &str) -> Result<Environment> {
    let mut env = Environment::new();
    for (offset, line) in source.lines().enumerate() {
        let number = offset + 1;
        if line.is_empty() {
            continue;
        }
        if line.trim() != line || line.starts_with('#') {
            bail!("line {number} must use the strict KEY=value subset");
        }
        let (key, value) = line
            .split_once('=')
            .with_context(|| format!("line {number} lacks '='"))?;
        if !valid_key(key) || !valid_value(value) {
            bail!("line {number} is outside the strict KEY=value subset");
        }
        if env.insert(key.to_owned(), value.to_owned()).is_some() {
            bail!("line {number} duplicates {key}");
        }
    }
    if env.is_empty() {
        bail!("environment file must not be empty");
    }
    Ok(env)
}

fn valid_key(key: &str) -> bool {
    key.starts_with("KXED")
        && key
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
}

fn valid_value(value: &str) -> bool {
    value.bytes().all(|byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':' | b'-' | b'/' | b',')
    })
}

fn validate(env: &Environment, preset: &Preset) -> Result<()> {
    if !env.keys().all(|key| allowed_key(key)) {
        bail!("contains a key outside the unified Config Repository");
    }
    expect(env, "KXED_ENV", "production")?;
    expect(env, "KXED__FABRIC__CLUSTER__ID", "kxed-production")?;
    expect(env, "KXED__SERVER__HTTP__BIND", "127.0.0.1:8080")?;
    validate_network(env, preset.network)?;
    validate_workload(env, preset.workload)?;
    validate_listener(env, preset.listener)?;
    validate_operations(env, preset)?;
    Ok(())
}

/// 密钥写进 `EnvironmentFile` 会同时落进仓库和 `/proc/<pid>/environ`，因此 PSK 由运维写进挂载目录的 `environments/production/fabric.toml`，其余密钥由部署平台的 secret 注入；每个 preset 都把 ops endpoint 放到只监听 loopback 的运维端口，代理与 liveness 脚本只认这一个地址。
fn validate_operations(env: &Environment, preset: &Preset) -> Result<()> {
    for key in MESH_SECRETS.iter().chain(&RUNTIME_SECRETS) {
        absent(env, key)?;
    }
    expect(env, "KXED_CONFIG_DIR", "/etc/kxed/config")?;
    expect(env, "KXED__SERVER__MANAGEMENT__BIND", "127.0.0.1:9090")?;
    validate_resources(env, preset)
}

/// 多个实例同时对外服务 HTTP 时进程内 session 与限流不成立，只承认 cache；唯一的 background 不对外服务，三者都可承认，N=1 preset 不加入 mesh 则不写这个键。
fn validate_resources(env: &Environment, preset: &Preset) -> Result<()> {
    absent(env, "KXED__RESOURCES__MODE")?;
    match (preset.network, preset.workload) {
        (Network::Distributed, Workload::App | Workload::Public) => {
            expect(env, PROCESS_LOCAL_KEY, "cache")
        }
        (Network::Distributed, Workload::Background) => {
            expect(env, PROCESS_LOCAL_KEY, "cache,session,rate_limit")
        }
        (Network::Local, _) => absent(env, PROCESS_LOCAL_KEY),
    }
}

fn allowed_key(key: &str) -> bool {
    (BOOTSTRAP.contains(&key) || key.starts_with("KXED__"))
        && !key.ends_with("_FILE")
        && !key.to_ascii_uppercase().contains("ROLE")
}

fn validate_network(env: &Environment, network: Network) -> Result<()> {
    match network {
        Network::Local => {
            absent(env, "KXED__FABRIC__CLUSTER__BIND")?;
            absent(env, "KXED__FABRIC__GOSSIP__BIND")?;
            expect(env, "KXED__FABRIC__SEEDS", "")?;
            absent(env, QUORUM_KEY)?;
            absent(env, EXPECTED_KEY)?;
            absent(env, "KXED__FABRIC__CLUSTER__ADVERTISE")?;
            absent(env, "KXED__FABRIC__GOSSIP__ADVERTISE")
        }
        Network::Distributed => {
            expect(env, "KXED__FABRIC__CLUSTER__BIND", "0.0.0.0:7900")?;
            expect(env, "KXED__FABRIC__GOSSIP__BIND", "0.0.0.0:7901")?;
            expect(env, "KXED__FABRIC__CLUSTER__ADVERTISE", "10.0.1.10:7900")?;
            expect(env, "KXED__FABRIC__GOSSIP__ADVERTISE", "10.0.1.10:7901")?;
            expect(env, "KXED__FABRIC__SEEDS", "kxed-seed.internal:7901")?;
            expect_quorum(env)
        }
    }
}

/// N>1 preset 只声明规模：quorum 由 expected_nodes 推出，显式写出的 quorum 仍须是不为 1 的严格多数派，否则 framework 拒绝启动，这里在部署资产层提前拦住。
fn expect_quorum(env: &Environment) -> Result<()> {
    let expected_key = EXPECTED_KEY;
    let Some(expected) = env
        .get(expected_key)
        .and_then(|value| value.parse::<i64>().ok())
    else {
        bail!(
            "expected {expected_key} to be the steady-state process count of a distributed preset"
        )
    };
    let quorum = effective_quorum(
        true,
        env.get(QUORUM_KEY).map(String::as_str),
        env.get(expected_key).map(String::as_str),
    )
    .map_err(anyhow::Error::msg)?;
    if quorum < 2 || 2 * quorum <= expected || quorum > expected {
        bail!(
            "placement quorum {quorum} must be a strict majority of {expected_key}={expected} and at least 2"
        );
    }
    Ok(())
}

fn validate_workload(env: &Environment, workload: Workload) -> Result<()> {
    let public = "KXED__SERVER__PUBLIC__ENABLED";
    let jobs = "KXED__TASKS__EXECUTION__ENABLED";
    let cron = "KXED__TASKS__SCHEDULING__ENABLED";
    match workload {
        Workload::App => {
            absent(env, public)?;
            absent(env, jobs)?;
            absent(env, cron)?;
            expect(env, "KXED__TASKS__CONCURRENCY", "256")
        }
        Workload::Public => {
            expect(env, public, "true")?;
            expect(env, jobs, "false")?;
            expect(env, cron, "false")?;
            absent(env, "KXED__TASKS__CONCURRENCY")
        }
        Workload::Background => {
            expect(env, public, "false")?;
            expect(env, jobs, "true")?;
            expect(env, cron, "true")?;
            expect(env, "KXED__TASKS__CONCURRENCY", "256")
        }
    }
}

/// 本机代理覆盖写入 `X-Forwarded-For`，公开 HTTP 按来源分桶限流；没有公开 HTTP 的角色不声明该策略。
fn validate_listener(env: &Environment, listener: Listener) -> Result<()> {
    let trusted_proxy = "KXED__SECURITY__TRUSTED_PROXY__POLICY";
    absent(env, "KXED__SERVER__TCP__BIND")?;
    absent(env, "KXED__SERVER__UDP__BIND")?;
    match listener {
        Listener::Nginx => {
            expect(env, trusted_proxy, "forwarded_headers")?;
            expect(env, TCP_MAIN, "127.0.0.1:19443")?;
            expect(env, UDP_MAIN, "127.0.0.1:19444")
        }
        Listener::Caddy => {
            expect(env, trusted_proxy, "forwarded_headers")?;
            expect(env, TCP_MAIN, "0.0.0.0:9443")?;
            expect(env, UDP_MAIN, "0.0.0.0:9444")
        }
        Listener::None => {
            absent(env, trusted_proxy)?;
            absent(env, TCP_MAIN)?;
            absent(env, UDP_MAIN)
        }
    }
}

fn expect(env: &Environment, key: &str, expected: &str) -> Result<()> {
    if env.get(key).map(String::as_str) != Some(expected) {
        bail!("expected {key}={expected}");
    }
    Ok(())
}

fn absent(env: &Environment, key: &str) -> Result<()> {
    if env.contains_key(key) {
        bail!("unexpected setting {key}");
    }
    Ok(())
}
