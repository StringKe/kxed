//! 每个容器的加固合同：init、只读根、去掉全部 capability、禁止提权、按 digest 固定镜像与 nofile 上限。

use super::{contract, text};
use anyhow::Result;
use serde_json::Value;

pub(super) fn validate_hardening(
    service: &Value,
    topology: &str,
    name: &str,
    nofile: bool,
) -> Result<()> {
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

pub(super) fn validate_pinned_image(service: &Value, topology: &str, name: &str) -> Result<()> {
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

fn integer(value: &Value, path: &[&str]) -> Option<i64> {
    path.iter()
        .try_fold(value, |item, key| item.get(*key))
        .and_then(Value::as_i64)
}
