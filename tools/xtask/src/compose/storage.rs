use super::{SECRET_DIR, contract, text};
use crate::support::config_layer::shadows_config_base;
use anyhow::Result;
use serde_json::{Map, Value};

pub(super) fn config_layer(
    topology: &str,
    name: &str,
    service: &Value,
    env: &Map<String, Value>,
) -> Result<()> {
    contract(
        !env.contains_key("KXED_CONFIG_DIR") && !mount_targets(service).any(shadows_config_base),
        format!(
            "{topology}/{name} must keep the image config base layer; mount secrets under {SECRET_DIR}"
        ),
    )
}

fn mount_targets(service: &Value) -> impl Iterator<Item = &str> {
    let entries = move |key: &str| {
        service
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    let tmpfs = entries("tmpfs")
        .filter_map(Value::as_str)
        .map(|entry| entry.split(':').next().unwrap_or(entry));
    entries("volumes")
        .chain(entries("secrets"))
        .chain(entries("configs"))
        .filter_map(|entry| text(entry, "target"))
        .chain(tmpfs)
}

pub(super) fn application(
    topology: &str,
    name: &str,
    service: &Value,
    env: &Map<String, Value>,
) -> Result<()> {
    if matches!(topology, "split" | "full-stack") {
        contract(
            !env.contains_key("KXED__TASKS__STORAGE__URL")
                && service
                    .get("secrets")
                    .and_then(Value::as_array)
                    .is_some_and(|secrets| {
                        secrets.iter().any(|secret| {
                            text(secret, "source") == Some("tasks_config")
                                && text(secret, "target")
                                    == Some(format!("{SECRET_DIR}/tasks.toml").as_str())
                        })
                    }),
            format!(
                "{topology}/{name} must mount the shared Task storage config without an environment override"
            ),
        )?;
        contract(
            service
                .pointer("/depends_on/postgres/condition")
                .and_then(Value::as_str)
                == Some("service_healthy"),
            format!("{topology}/{name} must wait for the Task database"),
        )
    } else {
        contract(
            env.get("KXED__TASKS__STORAGE__URL").and_then(Value::as_str)
                == Some("sqlite:///var/lib/kxed/tasks.sqlite?mode=rwc")
                && persistent_volume(service, "/var/lib/kxed"),
            format!(
                "{topology}/{name} must persist the configured SQLite Task database in a writable named volume"
            ),
        )
    }
}

pub(super) fn database(topology: &str, service: &Value) -> Result<()> {
    contract(
        persistent_volume(service, "/var/lib/postgresql"),
        format!("{topology}/postgres must persist Task state in a writable named volume"),
    )
}

fn persistent_volume(service: &Value, target: &str) -> bool {
    service
        .get("volumes")
        .and_then(Value::as_array)
        .is_some_and(|volumes| {
            volumes.iter().any(|volume| {
                text(volume, "type") == Some("volume")
                    && text(volume, "target") == Some(target)
                    && text(volume, "source").is_some_and(|source| !source.is_empty())
                    && volume.get("read_only").and_then(Value::as_bool) != Some(true)
            })
        })
}

#[cfg(test)]
mod tests {
    use super::super::{tests::hardened, validate_model};
    use serde_json::json;

    /// 基础层目录、其上级目录或单个基础文件被卷、secret、config 或 tmpfs 覆盖时，cookie 名与容量会退回框架默认值。
    #[test]
    fn rejects_mounts_that_shadow_the_image_config_base_layer() {
        let model = json!({"services": {"app": hardened("application:test")}});
        validate_model("n1", &model, "application:test").unwrap();
        let bind = |target: &str| json!({"type": "bind", "source": "./config", "target": target, "read_only": true});
        let shadows = [
            ("volumes", bind("/etc/kxed")),
            ("volumes", bind("/etc/kxed/environments")),
            ("volumes", bind("/etc/kxed/session.toml")),
            (
                "secrets",
                json!({"source": "session_config", "target": "/etc/kxed/session.toml"}),
            ),
            (
                "configs",
                json!({"source": "session_cfg", "target": "/etc/kxed/session.toml"}),
            ),
            ("tmpfs", json!("/etc/kxed:size=1m")),
        ];
        for (key, entry) in shadows {
            let mut model = model.clone();
            let service = &mut model["services"]["app"];
            let mut entries = service[key].as_array().cloned().unwrap_or_default();
            entries.push(entry.clone());
            service[key] = json!(entries);
            let error = validate_model("n1", &model, "application:test").unwrap_err();
            assert!(
                error.to_string().contains("image config base layer"),
                "{entry}: {error}"
            );
        }
    }
}
