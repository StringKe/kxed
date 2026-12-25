use super::{contract, object};
use anyhow::{Context, Result};
use serde_json::Value;

pub(super) const FILE: &str = "deploy/compose/n1/compose.yaml";

/// Compose override 删不掉基础文件里的环境变量：通用模板带上某个 plugin 的键，没编入该 plugin 的自有应用预检就报 no ConfigSection。
const PLUGIN_PREFIXES: &[&str] = &[
    "KXED__SECURITY__",
    "KXED__SESSION__",
    "KXED__AUTH__",
    "KXED__SERVER__TCP__LISTENERS__",
    "KXED__SERVER__UDP__LISTENERS__",
];

pub(super) fn validate(model: &Value) -> Result<()> {
    let app = object(model, "services")?
        .get("app")
        .with_context(|| format!("{FILE} lacks service app"))?;
    let leaked: Vec<_> = object(app, "environment")?
        .keys()
        .filter(|key| PLUGIN_PREFIXES.iter().any(|prefix| key.starts_with(prefix)))
        .collect();
    contract(
        leaked.is_empty(),
        format!(
            "{FILE} must only carry framework sections; move {leaked:?} to the application override such as deploy/compose/n1/full-backend.yaml"
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::super::tests::hardened;
    use super::validate;
    use serde_json::json;

    #[test]
    fn the_generic_template_carries_no_plugin_configuration() {
        let mut app = hardened("application:test");
        let error = validate(&json!({"services": {"app": app.clone()}})).unwrap_err();
        let policy = "KXED__SECURITY__TRUSTED_PROXY__POLICY";
        assert!(error.to_string().contains(policy), "{error}");
        let plugin = ["KXED__SECURITY__", "KXED__SESSION__", "KXED__AUTH__"];
        app["environment"]
            .as_object_mut()
            .unwrap()
            .retain(|key, _| !plugin.iter().any(|prefix| key.starts_with(prefix)));
        validate(&json!({"services": {"app": app}})).unwrap();
    }
}
