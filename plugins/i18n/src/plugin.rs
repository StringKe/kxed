use crate::validation::validation_messages;
use crate::I18nConfig;
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    ProcessLocalProbe,
};
use kxed_i18n::{load_dir, I18n, Locale};

pub struct I18nCapability;

impl PluginCapability for I18nCapability {}

/// 从 `i18n.dir` 加载 Fluent 目录，start 时提供 [`I18n`] 与改写 `Valid<..>` 字段文案的 `ValidationMessages`；
/// 目录缺失或为空、FTL 有错、可协商语言或默认语言缺目录都让启动失败。
#[derive(Default)]
pub struct I18nPlugin;

impl I18nPlugin {
    pub fn new() -> Self {
        Self
    }
}

impl Plugin for I18nPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<I18nCapability>();
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<I18nConfig>()?;
        load(&config).map(drop)
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<I18nConfig>()?;
        let i18n = ctx.provide(load(&config)?)?;
        ctx.provide(validation_messages(i18n))?;
        Ok(())
    }
}

fn load(config: &I18nConfig) -> PluginResult<I18n> {
    let failed = |error: &dyn std::fmt::Display| {
        PluginError::message(format!(
            "i18n: catalog {} failed to load: {error}",
            config.dir.display()
        ))
    };
    let (default, supported) = config.locales().map_err(|error| error.to_string())?;
    let catalog = load_dir(&config.dir)
        .map_err(|error| failed(&error))?
        .build();
    if catalog.is_empty() {
        return Err(failed(&"the directory has no <locale>/*.ftl catalogs"));
    }
    if supported.is_empty() && !catalog.contains(&default) {
        return Err(failed(&format!(
            "i18n.supported is empty, so the negotiable locales are the subdirectories {:?}, and default_locale {default} must be one of them",
            catalog.locales().iter().map(Locale::as_str).collect::<Vec<_>>()
        )));
    }
    let supported = if supported.is_empty() {
        catalog.locales()
    } else {
        supported
    };
    I18n::new(catalog, default, supported).map_err(|error| failed(&error))
}
