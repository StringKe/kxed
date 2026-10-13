use super::helpers::{contract, integer, text};
use anyhow::Result;
use serde_yaml_ng::Value;
use std::collections::HashMap;

pub(crate) const MANAGEMENT_BIND: &str = "0.0.0.0:9090";
pub(crate) const MANAGEMENT_PORT: i64 = 9090;

const MANAGEMENT_KEY: &str = "KXED__SERVER__MANAGEMENT__BIND";
const PSK_KEY: &str = "KXED__FABRIC__PSK";
const PSK_ACCEPT_KEY: &str = "KXED__FABRIC__PSK_ACCEPT";
/// `/healthz` 要等全部 plugin start 跑完才应答，预算须大于各 startup_timeout 之和；与 EC2 liveness 的 60 秒启动宽限一致。
const STARTUP_PROBE_BUDGET_SECS: i64 = 60;

/// 配了独立运维端口的进程会把 `/healthz`、`/readyz` 与 `/metrics` 从公网 HTTP router
/// 上摘掉，所以探针与 Prometheus 抓取必须一起搬过去，否则整批 Pod 探针 404。
pub(crate) fn validate(
    container: &Value,
    template: &Value,
    env: &HashMap<&str, &Value>,
    port_names: &[&str],
    name: &str,
) -> Result<()> {
    let management = env
        .get(MANAGEMENT_KEY)
        .and_then(|entry| text(entry, &["value"]));
    if let Some(bind) = management {
        contract(
            bind == MANAGEMENT_BIND,
            format!("Deployment/{name} must bind the operations port to {MANAGEMENT_BIND}"),
        )?;
        contract(
            port_names.contains(&"management"),
            format!("Deployment/{name} must declare the named management container port"),
        )?;
    }
    let probe_port = if management.is_some() {
        "management"
    } else {
        "http"
    };
    validate_probes(container, probe_port, name)?;
    validate_scrape(template, management.is_some(), name)?;
    validate_task_storage(env, name)?;
    validate_psk(env, name)
}

pub(crate) const SHARED_BACKENDS: [&str; 3] = [
    "KXED__SESSION__BACKEND",
    "KXED__CACHE__BACKEND",
    "KXED__SECURITY__RATE_LIMIT__BACKEND",
];

/// full-backend 是 3 副本带 seeds，进程内 session 与限流过不了预检，三项都要写 redis；模板不带 Redis，一项都不写。
pub(crate) fn validate_shared_backends(
    env: &HashMap<&str, &Value>,
    name: &str,
    full_backend: bool,
) -> Result<()> {
    let expected = full_backend.then_some("redis");
    for key in SHARED_BACKENDS {
        contract(
            env.get(key).and_then(|entry| text(entry, &["value"])) == expected,
            format!("Deployment/{name} must set {key} to {expected:?}; seeded full-backend replicas share session, cache and rate limit through redis.toml, and the template has no Redis"),
        )?;
    }
    Ok(())
}

fn validate_task_storage(env: &HashMap<&str, &Value>, name: &str) -> Result<()> {
    let key = "KXED__TASKS__STORAGE__URL";
    let entry = env.get(key).copied().unwrap_or(&Value::Null);
    contract(
        entry.get("value").is_none()
            && text(entry, &["valueFrom", "secretKeyRef", "name"]) == Some("kxed-task-storage")
            && text(entry, &["valueFrom", "secretKeyRef", "key"]) == Some("url")
            && super::helpers::at(entry, &["valueFrom", "secretKeyRef", "optional"]).and_then(Value::as_bool) != Some(true),
        format!("Deployment/{name} must read the shared Task database URL from the required kxed-task-storage Secret"),
    )?;
    contract(
        env.get("KXED__TASKS__STORAGE__NAMESPACE")
            .and_then(|entry| text(entry, &["value"]))
            == Some("kxed-production"),
        format!(
            "Deployment/{name} must retain the shared Task namespace during scaling and rollback"
        ),
    )
}

fn validate_probes(container: &Value, port: &str, name: &str) -> Result<()> {
    let actual = [
        (
            text(container, &["startupProbe", "httpGet", "path"]),
            text(container, &["startupProbe", "httpGet", "port"]),
        ),
        (
            text(container, &["readinessProbe", "httpGet", "path"]),
            text(container, &["readinessProbe", "httpGet", "port"]),
        ),
        (
            text(container, &["livenessProbe", "httpGet", "path"]),
            text(container, &["livenessProbe", "httpGet", "port"]),
        ),
    ];
    let expected = [
        (Some("/healthz"), Some(port)),
        (Some("/readyz"), Some(port)),
        (Some("/healthz"), Some(port)),
    ];
    contract(
        actual == expected,
        format!("Deployment/{name} must serve the complete probe contract on the {port} port"),
    )?;
    let startup = |key: &str| integer(container, &["startupProbe", key]);
    contract(
        startup("timeoutSeconds").is_some_and(|seconds| seconds > 0),
        format!("Deployment/{name} startupProbe must set timeoutSeconds explicitly"),
    )?;
    let budget = startup("failureThreshold").unwrap_or(3) * startup("periodSeconds").unwrap_or(10);
    contract(
        budget >= STARTUP_PROBE_BUDGET_SECS,
        format!("Deployment/{name} startupProbe failureThreshold * periodSeconds must be at least {STARTUP_PROBE_BUDGET_SECS} seconds"),
    )
}

fn validate_scrape(template: &Value, separate: bool, name: &str) -> Result<()> {
    let annotation = |key| text(template, &["metadata", "annotations", key]);
    let port = if separate { "9090" } else { "8080" };
    contract(
        annotation("prometheus.io/scrape") == Some("true")
            && annotation("prometheus.io/path") == Some("/metrics")
            && annotation("prometheus.io/port") == Some(port),
        format!("Deployment/{name} must scrape metrics from the {port} Pod port"),
    )
}

/// PSK 与轮换用的 accept 钥都是全集群共享密钥。明文写进 manifest 等于提交进仓库，因此只接受 Secret 引用。
fn validate_psk(env: &HashMap<&str, &Value>, name: &str) -> Result<()> {
    for key in [PSK_KEY, PSK_ACCEPT_KEY] {
        let Some(entry) = env.get(key) else {
            continue;
        };
        contract(
            entry.get("value").is_none(),
            format!("Deployment/{name} must not carry a literal {key}"),
        )?;
        let secret = &["valueFrom", "secretKeyRef"];
        contract(
            text(entry, &[secret[0], secret[1], "name"]).is_some_and(|value| !value.is_empty())
                && text(entry, &[secret[0], secret[1], "key"])
                    .is_some_and(|value| !value.is_empty()),
            format!("Deployment/{name} must read {key} from a named Secret key"),
        )?;
    }
    Ok(())
}

pub(crate) fn require_cluster_authentication(
    env: &HashMap<&str, &Value>,
    name: &str,
) -> Result<()> {
    contract(
        env.contains_key(PSK_KEY),
        format!("Deployment/{name} must authenticate the Fabric mesh with {PSK_KEY}"),
    )?;
    contract(
        env.contains_key(MANAGEMENT_KEY),
        format!("Deployment/{name} must isolate operations endpoints with {MANAGEMENT_KEY}"),
    )
}

#[cfg(test)]
mod tests {
    use super::{validate_probes, validate_psk};
    use serde_json::{json, Value};
    use std::collections::HashMap;

    #[test]
    fn the_rotation_accept_key_is_only_read_from_a_secret() {
        let reference = serde_yaml_ng::to_value(json!({"valueFrom": {"secretKeyRef": {"name": "kxed-fabric", "key": "psk_accept", "optional": true}}})).unwrap();
        let literal = serde_yaml_ng::to_value(json!({"value": "shared"})).unwrap();
        let env = HashMap::from([("KXED__FABRIC__PSK_ACCEPT", &reference)]);
        validate_psk(&env, "kxed-test").unwrap();
        let env = HashMap::from([("KXED__FABRIC__PSK_ACCEPT", &literal)]);
        let error = validate_psk(&env, "kxed-test").unwrap_err().to_string();
        assert!(
            error.contains("literal KXED__FABRIC__PSK_ACCEPT"),
            "{error}"
        );
    }

    fn probes(mut startup: Value) -> anyhow::Result<()> {
        startup["httpGet"] = json!({ "path": "/healthz", "port": "http" });
        let container = serde_yaml_ng::to_value(json!({
            "startupProbe": startup,
            "readinessProbe": { "httpGet": { "path": "/readyz", "port": "http" } },
            "livenessProbe": { "httpGet": { "path": "/healthz", "port": "http" } },
        }))
        .unwrap();
        validate_probes(&container, "http", "kxed-test")
    }

    #[test]
    fn startup_probe_covers_the_sixty_second_start_budget() {
        probes(json!({ "timeoutSeconds": 2, "periodSeconds": 2, "failureThreshold": 30 })).unwrap();
        for short in [
            json!({ "timeoutSeconds": 1, "periodSeconds": 1, "failureThreshold": 30 }),
            json!({ "timeoutSeconds": 1 }),
        ] {
            let error = probes(short.clone()).unwrap_err().to_string();
            assert!(error.contains("at least 60 seconds"), "{short}: {error}");
        }
    }

    #[test]
    fn startup_probe_states_its_timeout() {
        let error = probes(json!({ "periodSeconds": 2, "failureThreshold": 30 }))
            .unwrap_err()
            .to_string();
        assert!(error.contains("timeoutSeconds explicitly"), "{error}");
    }
}
