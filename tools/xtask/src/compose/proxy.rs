use super::contract;
use anyhow::Result;
use serde_json::{Map, Value};

const TRUSTED_PROXY_KEY: &str = "KXED__SECURITY__TRUSTED_PROXY__POLICY";
const EXEMPT_KEY: &str = "KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES";
const SOURCE_QUOTA_KEY: &str = "KXED__SERVER__CONNECTIONS__MAX_PER_SOURCE";

/// 代理拓扑的入口覆盖写入 `X-Forwarded-For`，按来源分桶才不会让单个客户端耗尽全进程限流；直连拓扑的来源 header 由客户端控制，只能按对端地址分桶，公网绑定未声明策略时进程拒绝启动。
pub(super) fn validate(topology: &str, name: &str, env: &Map<String, Value>) -> Result<()> {
    let behind_proxy = matches!(topology, "nginx" | "caddy" | "full-stack");
    let expected = if behind_proxy {
        "forwarded_headers"
    } else {
        "peer"
    };
    contract(
        env.get(TRUSTED_PROXY_KEY).and_then(Value::as_str) == Some(expected),
        format!(
            "{topology}/{name} must set {TRUSTED_PROXY_KEY}={expected}: forwarded_headers exactly when a reverse proxy overwrites X-Forwarded-For, peer otherwise"
        ),
    )?;
    if !behind_proxy {
        return Ok(());
    }
    validate_exempt_sources(topology, name, env)
}

/// 代理后的全部连接都以代理地址为来源：不豁免代理网段时全体客户端共用一份来源配额，把 max_per_source 调到总上限又会让单个客户端占满全部名额，因此单客户端上限交给代理。
fn validate_exempt_sources(topology: &str, name: &str, env: &Map<String, Value>) -> Result<()> {
    let sources = env
        .get(EXEMPT_KEY)
        .and_then(Value::as_str)
        .unwrap_or_default();
    contract(
        !sources.trim().is_empty(),
        format!(
            "{topology}/{name} must set {EXEMPT_KEY} to the proxy network; otherwise every client behind the proxy shares one per-source connection quota"
        ),
    )?;
    contract(
        !env.contains_key(SOURCE_QUOTA_KEY),
        format!(
            "{topology}/{name} must keep the default {SOURCE_QUOTA_KEY} behind a proxy; the proxy network is exempt and the proxy caps each client"
        ),
    )
}
