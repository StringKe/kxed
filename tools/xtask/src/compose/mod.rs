mod operations;
mod proxy;
pub(crate) mod secrets;
mod storage;
mod template;
#[cfg(test)]
mod tests;

use crate::support::config_layer::SECRET_DIR;
use crate::{support, support::output};
use anyhow::{bail, Context, Result};
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

const TOPOLOGIES: &[&str] = &["n1", "nginx", "caddy", "split", "full-stack"];

pub fn run() -> Result<()> {
    let root = support::workspace_root();
    let image =
        std::env::var("KXED_IMAGE").unwrap_or_else(|_| "kxed-full-backend:local".to_owned());
    for topology in TOPOLOGIES {
        let model = render(&root, &topology_files(topology), topology)?;
        validate_model(topology, &model, &image)?;
        println!("PASS: {topology} normalized Compose model satisfies the contract");
    }
    let model = render(&root, &[template::FILE.to_owned()], template::FILE)?;
    template::validate(&model)?;
    println!("PASS: the generic n1 template carries no plugin configuration");
    Ok(())
}

fn render(root: &Path, files: &[String], label: &str) -> Result<Value> {
    let mut command = Command::new("docker");
    command.arg("compose");
    for file in files {
        command.arg("-f").arg(root.join(file));
    }
    let result = output(
        command
            .args(["config", "--format", "json"])
            .current_dir(root),
    )?;
    serde_json::from_slice(&result.stdout)
        .with_context(|| format!("{label} did not render valid Compose JSON"))
}

/// n1 是通用模板加 full-backend 叠加文件，合同按两者合并后的模型判定。
fn topology_files(topology: &str) -> Vec<String> {
    let mut files = vec![format!("deploy/compose/{topology}/compose.yaml")];
    if topology == "n1" {
        files.push("deploy/compose/n1/full-backend.yaml".to_owned());
    }
    files
}

fn validate_model(topology: &str, model: &Value, image: &str) -> Result<()> {
    let services = object(model, "services")?;
    let (expected, applications, proxies, data) = topology_contract(topology)?;
    let actual: BTreeSet<_> = services.keys().map(String::as_str).collect();
    contract(
        actual == expected,
        format!("{topology} has the wrong service set"),
    )?;
    for (name, capabilities) in applications {
        let service = member(services, name, topology)?;
        validate_application(topology, name, service, image, capabilities)?;
    }
    for name in proxies {
        let service = member(services, name, topology)?;
        validate_hardening(service, topology, name, true)?;
        validate_pinned_image(service, topology, name)?;
    }
    for name in data {
        let service = member(services, name, topology)?;
        validate_hardening(service, topology, name, false)?;
        validate_pinned_image(service, topology, name)?;
        if name == "postgres" {
            storage::database(topology, service)?;
        }
    }
    Ok(())
}

type Capabilities = (&'static str, &'static str, &'static str);
type TopologyContract = (
    BTreeSet<&'static str>,
    Vec<(&'static str, Capabilities)>,
    Vec<&'static str>,
    Vec<&'static str>,
);

fn topology_contract(topology: &str) -> Result<TopologyContract> {
    let all = ("true", "true", "true");
    let contract = match topology {
        "n1" => (vec!["app"], vec![("app", all)], vec![], vec![]),
        "nginx" => (
            vec!["app", "nginx"],
            vec![("app", all)],
            vec!["nginx"],
            vec![],
        ),
        "caddy" => (
            vec!["app", "caddy"],
            vec![("app", all)],
            vec!["caddy"],
            vec![],
        ),
        "split" => (
            vec!["public", "background", "postgres"],
            vec![
                ("public", ("true", "false", "false")),
                ("background", ("false", "true", "true")),
            ],
            vec![],
            vec!["postgres"],
        ),
        "full-stack" => (
            vec!["app", "nginx", "postgres", "redis"],
            vec![("app", all)],
            vec!["nginx"],
            vec!["postgres", "redis"],
        ),
        _ => bail!("unknown Compose topology: {topology}"),
    };
    Ok((
        contract.0.into_iter().collect(),
        contract.1,
        contract.2,
        contract.3,
    ))
}

fn validate_application(
    topology: &str,
    name: &str,
    service: &Value,
    image: &str,
    capabilities: Capabilities,
) -> Result<()> {
    validate_hardening(service, topology, name, true)?;
    contract(
        text(service, "image") == Some(image),
        format!("{topology}/{name} must use the shared application image"),
    )?;
    contract(
        text(service, "user") == Some("10001:10001"),
        format!("{topology}/{name} must run as UID/GID 10001"),
    )?;
    let env = object(service, "environment")?;
    contract(
        env.keys().all(|key| allowed_config_key(key)),
        format!("{topology}/{name} contains an unsupported configuration key"),
    )?;
    expect_env(env, "KXED_ENV", "production", topology, name)?;
    expect_env(
        env,
        "KXED__SERVER__PUBLIC__ENABLED",
        capabilities.0,
        topology,
        name,
    )?;
    expect_env(
        env,
        "KXED__TASKS__EXECUTION__ENABLED",
        capabilities.1,
        topology,
        name,
    )?;
    expect_env(
        env,
        "KXED__TASKS__SCHEDULING__ENABLED",
        capabilities.2,
        topology,
        name,
    )?;
    storage::config_layer(topology, name, service, env)?;
    proxy::validate(topology, name, env)?;
    operations::validate(topology, name, service, env, topology == "split")?;
    storage::application(topology, name, service, env)?;
    validate_access_key(topology, name, service, env)?;
    if topology != "full-stack" {
        expect_env(
            env,
            "KXED__SESSION__COOKIE__SECURE",
            "false",
            topology,
            name,
        )?;
    }
    Ok(())
}

/// JWT 与 cookie 签名密钥：image 配置不带可用值，配置目录拓扑挂载 secret 文件，其余拓扑从运行者环境注入，缺失时进程拒绝启动。
fn validate_access_key(
    topology: &str,
    name: &str,
    service: &Value,
    env: &Map<String, Value>,
) -> Result<()> {
    for (source, file, key, label) in [
        (
            "auth_config",
            "auth.toml",
            "KXED__AUTH__JWT__SECRET",
            "auth.jwt.secret",
        ),
        (
            "session_config",
            "session.toml",
            "KXED__SESSION__COOKIE__PROTECTION__KEY_BASE64",
            "session.cookie.protection.key_base64",
        ),
    ] {
        let target = format!("{SECRET_DIR}/{file}");
        let mounted = service
            .get("secrets")
            .and_then(Value::as_array)
            .is_some_and(|secrets| {
                secrets.iter().any(|secret| {
                    text(secret, "source") == Some(source)
                        && text(secret, "target") == Some(target.as_str())
                })
            });
        let injected = env.contains_key(key);
        let valid = if matches!(topology, "split" | "full-stack") {
            mounted && !injected
        } else {
            injected && !mounted
        };
        contract(
            valid,
            format!("{topology}/{name} must receive {label} from its deployment secret"),
        )?;
    }
    Ok(())
}

fn validate_hardening(service: &Value, topology: &str, name: &str, nofile: bool) -> Result<()> {
    let enabled = |key| service.get(key).and_then(Value::as_bool) == Some(true);
    contract(
        enabled("init") && enabled("read_only"),
        format!("{topology}/{name} must enable init and a read-only root"),
    )?;
    let drops = service.get("cap_drop").and_then(Value::as_array);
    contract(
        drops.is_some_and(|items| items.len() == 1 && items[0].as_str() == Some("ALL")),
        format!("{topology}/{name} must drop every capability"),
    )?;
    let additions = service.get("cap_add");
    let allowed = if name == "caddy" {
        additions
            .and_then(Value::as_array)
            .is_some_and(|items| items.len() == 1 && items[0].as_str() == Some("NET_BIND_SERVICE"))
    } else {
        additions.is_none_or(|value| value.as_array().is_some_and(Vec::is_empty))
    };
    contract(
        allowed,
        format!("{topology}/{name} has invalid cap_add; only Caddy requires NET_BIND_SERVICE"),
    )?;
    let security = service.get("security_opt").and_then(Value::as_array);
    contract(
        security.is_some_and(|items| {
            items
                .iter()
                .any(|item| item.as_str() == Some("no-new-privileges:true"))
        }),
        format!("{topology}/{name} must disable new privileges"),
    )?;
    if nofile {
        let soft = integer(service, &["ulimits", "nofile", "soft"]);
        let hard = integer(service, &["ulimits", "nofile", "hard"]);
        contract(
            soft == Some(65_536) && hard == Some(65_536),
            format!("{topology}/{name} must set nofile to 65536"),
        )?;
    }
    Ok(())
}

fn validate_pinned_image(service: &Value, topology: &str, name: &str) -> Result<()> {
    let image = text(service, "image").unwrap_or_default();
    let pinned = image.rsplit_once("@sha256:").is_some_and(|(base, digest)| {
        !base.is_empty()
            && digest.len() == 64
            && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
    });
    contract(
        pinned,
        format!("{topology}/{name} must pin its image by sha256"),
    )
}

fn allowed_config_key(key: &str) -> bool {
    (key == "KXED_ENV" || key == "KXED_CONFIG_DIR" || key.starts_with("KXED__"))
        && !key.ends_with("_FILE")
        && !key.to_ascii_uppercase().contains("ROLE")
}

fn expect_env(
    env: &Map<String, Value>,
    key: &str,
    expected: &str,
    topology: &str,
    name: &str,
) -> Result<()> {
    contract(
        env.get(key).and_then(Value::as_str) == Some(expected),
        format!("{topology}/{name} must set {key}={expected}"),
    )
}

fn object<'a>(value: &'a Value, key: &str) -> Result<&'a Map<String, Value>> {
    value
        .get(key)
        .and_then(Value::as_object)
        .with_context(|| format!("{key} must be an object"))
}

fn member<'a>(services: &'a Map<String, Value>, name: &str, topology: &str) -> Result<&'a Value> {
    services
        .get(name)
        .with_context(|| format!("{topology} lacks service {name}"))
}

pub(crate) fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn integer(value: &Value, path: &[&str]) -> Option<i64> {
    path.iter()
        .try_fold(value, |item, key| item.get(*key))
        .and_then(Value::as_i64)
}

pub(crate) fn contract(condition: bool, message: String) -> Result<()> {
    if !condition {
        bail!(message);
    }
    Ok(())
}
