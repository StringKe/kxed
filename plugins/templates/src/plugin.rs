use crate::render::EnvSetup;
use crate::{Templates, TemplatesConfig};
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    ProcessLocalProbe,
};
use minijinja::Environment;
use std::path::PathBuf;
use std::sync::Arc;

pub struct TemplatesCapability;

impl PluginCapability for TemplatesCapability {}

/// 从 `templates.dir` 加载 MiniJinja 模板，start 时提供 [`Templates`]。
#[derive(Default)]
pub struct TemplatesPlugin {
    setup: Option<EnvSetup>,
}

impl TemplatesPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册过滤器、函数与全局变量；`templates.autoreload` 开启时每次重建 `Environment` 都会再调用一次。
    #[must_use]
    pub fn with_env<F>(mut self, setup: F) -> Self
    where
        F: Fn(&mut Environment<'static>) + Send + Sync + 'static,
    {
        self.setup = Some(Arc::new(setup));
        self
    }
}

impl Plugin for TemplatesPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<TemplatesCapability>();
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<TemplatesConfig>()?;
        template_dir(&config)?;
        autoreload_supported(&config)
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<TemplatesConfig>()?;
        let dir = template_dir(&config)?;
        let templates = if config.autoreload {
            reloading(dir, self.setup.clone())?
        } else {
            Templates::fixed(&dir, self.setup.as_ref())
        };
        ctx.provide(templates)?;
        Ok(())
    }
}

fn template_dir(config: &TemplatesConfig) -> PluginResult<PathBuf> {
    std::fs::canonicalize(&config.dir)
        .ok()
        .filter(|dir| dir.is_dir())
        .ok_or_else(|| {
            PluginError::message(format!(
                "templates: templates.dir {} is not an existing directory",
                config.dir.display()
            ))
        })
}

fn autoreload_supported(config: &TemplatesConfig) -> PluginResult {
    if config.autoreload && !cfg!(feature = "autoreload") {
        return Err(PluginError::message(AUTORELOAD_FEATURE));
    }
    Ok(())
}

const AUTORELOAD_FEATURE: &str = "templates: templates.autoreload = true needs the kxed-plugin-templates `autoreload` feature (kxed feature `templates-autoreload`)";

#[cfg(feature = "autoreload")]
fn reloading(dir: PathBuf, setup: Option<EnvSetup>) -> PluginResult<Templates> {
    let templates = Templates::reloading(dir, setup).map_err(|error| {
        PluginError::message(format!("templates: autoreload environment: {error}"))
    })?;
    tracing::warn!(
        recheck = ?crate::fingerprint::RECHECK,
        "templates.autoreload is on: a background thread rescans the template directory at every recheck interval and renders run one at a time; use it only in development"
    );
    Ok(templates)
}

#[cfg(not(feature = "autoreload"))]
fn reloading(_dir: PathBuf, _setup: Option<EnvSetup>) -> PluginResult<Templates> {
    Err(PluginError::message(AUTORELOAD_FEATURE))
}

#[cfg(test)]
mod tests {
    use super::{TemplatesPlugin, AUTORELOAD_FEATURE};
    use kxed_core::plugin::{Plugin, ProcessLocalProbe};
    use kxed_core::ConfigLoader;

    fn check(dir: &std::path::Path, autoreload: bool) -> Result<(), String> {
        let config = ConfigLoader::testing()
            .with_override("templates.dir", dir.display().to_string())
            .and_then(|loader| loader.with_override("templates.autoreload", autoreload))
            .and_then(|loader| loader.load())
            .expect("templates config");
        TemplatesPlugin::check_type_config(&ProcessLocalProbe::new(config, Vec::new()))
            .map_err(|error| error.to_string())
    }

    #[test]
    fn a_missing_template_directory_fails_the_type_check() {
        let root = tempfile::tempdir().expect("temporary directory");
        let error = check(&root.path().join("absent"), false).expect_err("missing directory");
        assert!(error.contains("templates.dir"), "{error}");
        check(root.path(), false).expect("an existing directory passes");
    }

    /// 预检拒绝的同一份配置让启动按配置错误失败，文案一致。
    #[tokio::test]
    async fn a_missing_template_directory_fails_startup_as_a_configuration_error() {
        let root = tempfile::tempdir().expect("temporary directory");
        let absent = root.path().join("absent");
        let checked = check(&absent, false).expect_err("the config check rejects it");
        let error = kxed_core::testing::PluginHarness::new()
            .config_override("templates.dir", absent.display().to_string())
            .plugin(TemplatesPlugin::new())
            .boot()
            .await
            .err()
            .expect("startup fails closed");
        assert!(error.is_configuration(), "{error}");
        assert!(error.to_string().contains(&checked), "{error}");
    }

    #[test]
    fn autoreload_passes_the_type_check_only_with_the_feature() {
        let root = tempfile::tempdir().expect("temporary directory");
        let checked = check(root.path(), true);
        if cfg!(feature = "autoreload") {
            checked.expect("the feature is compiled in");
        } else {
            assert_eq!(
                checked.expect_err("the feature is missing"),
                AUTORELOAD_FEATURE
            );
        }
    }
}
