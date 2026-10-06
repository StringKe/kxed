use crate::render::EnvSetup;
use crate::{Templates, TemplatesConfig};
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
};
use minijinja::Environment;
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

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<TemplatesConfig>()?;
        let dir = std::fs::canonicalize(&config.dir)
            .ok()
            .filter(|dir| dir.is_dir())
            .ok_or_else(|| {
                PluginError::message(format!(
                    "templates: templates.dir {} is not an existing directory",
                    config.dir.display()
                ))
            })?;
        let templates = if config.autoreload {
            reloading(dir, self.setup.clone())?
        } else {
            Templates::fixed(&dir, self.setup.as_ref())
        };
        ctx.provide(templates)?;
        Ok(())
    }
}

#[cfg(feature = "autoreload")]
fn reloading(dir: std::path::PathBuf, setup: Option<EnvSetup>) -> PluginResult<Templates> {
    Ok(Templates::reloading(dir, setup))
}

#[cfg(not(feature = "autoreload"))]
fn reloading(_dir: std::path::PathBuf, _setup: Option<EnvSetup>) -> PluginResult<Templates> {
    Err(PluginError::message(
        "templates: templates.autoreload = true needs the kxed-plugin-templates `autoreload` feature",
    ))
}
