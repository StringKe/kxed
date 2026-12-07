//! `I18nPlugin` 的词库装载逻辑：支持磁盘目录、声明式内存 bundle 以及两者的混合叠加。

use crate::i18n::I18nConfig;
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_i18n::{load_dir, Catalog, I18n, Locale};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct PluginCatalogSource {
    pub dir: Option<PathBuf>,
    pub default_locale: Option<String>,
    pub supported: Option<Vec<String>>,
    pub bundles: Vec<(String, String)>,
}

impl PluginCatalogSource {
    pub fn disk_dir(&self, config: &I18nConfig) -> Option<PathBuf> {
        if let Some(dir) = &self.dir {
            return Some(dir.clone());
        }
        self.bundles.is_empty().then(|| config.dir.clone())
    }

    pub fn resolve_locales(&self, config: &I18nConfig) -> PluginResult<(Locale, Vec<Locale>)> {
        if self.default_locale.is_none() && self.supported.is_none() {
            return config.locales().map_err(|error| error.to_string().into());
        }
        let default_raw = self
            .default_locale
            .as_deref()
            .unwrap_or(&config.default_locale);
        let default = Locale::parse(default_raw).map_err(|error| {
            PluginError::message(format!(
                "i18n: invalid default_locale `{default_raw}`: {error}"
            ))
        })?;
        let raw_supported: Vec<&str> = match &self.supported {
            Some(list) => list.iter().map(String::as_str).collect(),
            None => config.supported.iter().map(String::as_str).collect(),
        };
        let mut supported = Vec::with_capacity(raw_supported.len());
        for tag in raw_supported {
            let locale = Locale::parse(tag).map_err(|error| {
                PluginError::message(format!("i18n: invalid supported locale `{tag}`: {error}"))
            })?;
            if !supported.contains(&locale) {
                supported.push(locale);
            }
        }
        if !supported.contains(&default) {
            return Err(PluginError::message(format!(
                "i18n: default_locale {default} must be listed in supported"
            )));
        }
        Ok((default, supported))
    }

    pub fn load(&self, config: &I18nConfig) -> PluginResult<I18n> {
        let (default, supported) = self.resolve_locales(config)?;
        let disk_dir = self.disk_dir(config);
        let failed = |error: &dyn std::fmt::Display| match &disk_dir {
            Some(dir) => PluginError::message(format!(
                "i18n: catalog {} failed to load: {error}",
                dir.display()
            )),
            None => PluginError::message(format!("i18n: catalog failed to load: {error}")),
        };
        let mut builder = if let Some(dir) = &disk_dir {
            load_dir(dir).map_err(|error| failed(&error))?
        } else {
            Catalog::builder()
        };
        for (locale, ftl) in &self.bundles {
            builder = builder.add_ftl(locale, ftl).map_err(|error| {
                PluginError::message(format!("i18n: bundle `{locale}` failed to load: {error}"))
            })?;
        }
        let catalog = builder.build();
        if catalog.is_empty() {
            let reason = if disk_dir.is_some() {
                "the directory has no <locale>/*.ftl catalogs"
            } else {
                "no Fluent messages were loaded from declarative bundles"
            };
            return Err(failed(&reason));
        }
        I18n::new(catalog, default, supported).map_err(|error| failed(&error))
    }
}

pub(super) fn load_from_dir(config: &I18nConfig, dir: &Path) -> PluginResult<I18n> {
    let failed = |error: &dyn std::fmt::Display| {
        PluginError::message(format!(
            "i18n: catalog {} failed to load: {error}",
            dir.display()
        ))
    };
    let (default, supported) = config.locales().map_err(|error| error.to_string())?;
    let catalog = load_dir(dir).map_err(|error| failed(&error))?.build();
    if catalog.is_empty() {
        return Err(failed(&"the directory has no <locale>/*.ftl catalogs"));
    }
    I18n::new(catalog, default, supported).map_err(|error| failed(&error))
}
