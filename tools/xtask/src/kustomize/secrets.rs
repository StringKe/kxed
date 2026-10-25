//! 密钥键只能经 Secret 引用进入容器：manifest 里的字面 `value` 与 ConfigMap 里的同名键都等于把密钥提交进仓库。

use super::json_path::{contract, display_name, text};
use crate::support::config_layer::{MESH_SECRETS, RUNTIME_SECRETS};
use anyhow::Result;
use serde_norway::Value;

const POD_SPECS: [&[&str]; 2] = [
    &["spec", "template", "spec"],
    &["spec", "jobTemplate", "spec", "template", "spec"],
];
const CONTAINER_LISTS: [&str; 3] = ["containers", "initContainers", "ephemeralContainers"];

fn is_secret(key: &str) -> bool {
    RUNTIME_SECRETS
        .into_iter()
        .chain(MESH_SECRETS)
        .any(|secret| secret == key)
}

pub(super) fn validate(documents: &[Value]) -> Result<()> {
    for document in documents {
        let kind = text(document, &["kind"]).unwrap_or_default();
        let name = display_name(document);
        if kind == "ConfigMap" {
            validate_config_map(document, name)?;
        }
        let pods = POD_SPECS
            .iter()
            .filter_map(|path| super::json_path::at(document, path))
            .chain((kind == "Pod").then(|| document.get("spec")).flatten());
        for pod in pods {
            for list in CONTAINER_LISTS {
                for container in pod
                    .get(list)
                    .and_then(Value::as_sequence)
                    .into_iter()
                    .flatten()
                {
                    validate_env(container, kind, name)?;
                }
            }
        }
    }
    Ok(())
}

fn validate_env(container: &Value, kind: &str, name: &str) -> Result<()> {
    let entries = container.get("env").and_then(Value::as_sequence);
    for entry in entries.into_iter().flatten() {
        let Some(key) = text(entry, &["name"]).filter(|key| is_secret(key)) else {
            continue;
        };
        contract(
            entry.get("value").is_none(),
            format!("{kind}/{name} must not carry a literal {key}"),
        )?;
        let reference = |field| {
            text(entry, &["valueFrom", "secretKeyRef", field])
                .is_some_and(|value| !value.is_empty())
        };
        contract(
            reference("name") && reference("key"),
            format!("{kind}/{name} must read {key} from a named Secret key"),
        )?;
    }
    Ok(())
}

fn validate_config_map(document: &Value, name: &str) -> Result<()> {
    for section in ["data", "binaryData"] {
        let keys = document.get(section).and_then(Value::as_mapping);
        for key in keys
            .into_iter()
            .flatten()
            .filter_map(|(key, _)| key.as_str())
        {
            contract(
                !is_secret(key),
                format!(
                    "ConfigMap/{name} must not carry {key}; secret keys are read from a Secret"
                ),
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::validate;
    use crate::kustomize::parse_documents;
    use crate::support::workspace_root;
    use serde_json::json;
    use serde_norway::Value;

    fn deployment(env: serde_json::Value) -> Vec<Value> {
        vec![serde_norway::to_value(json!({
            "kind": "Deployment",
            "metadata": {"name": "kxed"},
            "spec": {"template": {"spec": {"containers": [{"name": "app", "env": env}]}}},
        }))
        .unwrap()]
    }

    const KEYS: [&str; 6] = [
        "KXED_CREDENTIALS_KEY",
        "KXED__AUTH__JWT__SECRET",
        "KXED__APP__KEY",
        "KXED__SESSION__COOKIE__PROTECTION__KEY",
        "KXED__FABRIC__PSK",
        "KXED__FABRIC__PSK_ACCEPT",
    ];

    #[test]
    fn secret_keys_are_only_read_from_secret_references() {
        for key in KEYS {
            validate(&deployment(json!([{"name": key, "valueFrom": {"secretKeyRef": {"name": "kxed-secrets", "key": "value", "optional": true}}}]))).unwrap();
            let literal = deployment(json!([{"name": key, "value": "c2VjcmV0"}]));
            let error = validate(&literal).unwrap_err().to_string();
            assert!(error.contains(&format!("literal {key}")), "{error}");
            assert!(!error.contains("c2VjcmV0"), "{error}");
            for reference in [
                json!({"configMapKeyRef": {"name": "kxed", "key": "value"}}),
                json!({"secretKeyRef": {"name": "", "key": "value"}}),
                json!({"fieldRef": {"fieldPath": "metadata.name"}}),
            ] {
                let error = validate(&deployment(json!([{"name": key, "valueFrom": reference}])))
                    .unwrap_err()
                    .to_string();
                assert!(
                    error.contains(&format!("{key} from a named Secret key")),
                    "{error}"
                );
            }
        }
        validate(&deployment(
            json!([{"name": "KXED_ENV", "value": "production"}]),
        ))
        .unwrap();
    }

    #[test]
    fn init_containers_and_config_maps_cannot_carry_secret_keys() {
        let mut documents = deployment(json!([]));
        documents[0]["spec"]["template"]["spec"]["initContainers"] = serde_norway::to_value(
            json!([{"name": "init", "env": [{"name": "KXED__APP__KEY", "value": "x"}]}]),
        )
        .unwrap();
        let error = validate(&documents).unwrap_err().to_string();
        assert!(error.contains("literal KXED__APP__KEY"), "{error}");
        for section in ["data", "binaryData"] {
            let config_map = serde_norway::to_value(json!({"kind": "ConfigMap", "metadata": {"name": "kxed-env"}, section: {"KXED_ENV": "production", "KXED_CREDENTIALS_KEY": "c2VjcmV0"}})).unwrap();
            let error = validate(&[config_map]).unwrap_err().to_string();
            assert!(
                error.contains("ConfigMap/kxed-env") && error.contains("KXED_CREDENTIALS_KEY"),
                "{error}"
            );
            assert!(!error.contains("c2VjcmV0"), "{error}");
        }
    }

    #[test]
    fn repository_deployments_read_secret_keys_from_secrets() {
        for file in [
            "deploy/k8s/template/workload/deployment.yaml",
            "deploy/k8s/split/public-deployment.yaml",
            "deploy/k8s/split/background-deployment.yaml",
        ] {
            let source = std::fs::read_to_string(workspace_root().join(file)).unwrap();
            validate(&parse_documents(&source, file).unwrap()).unwrap();
        }
    }
}
