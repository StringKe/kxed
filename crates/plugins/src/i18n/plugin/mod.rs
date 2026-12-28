#[cfg(feature = "i18n-db")]
mod db_overrides;

use crate::i18n::loader::{PluginCatalogSource, load_from_dir};
use crate::i18n::reload::{WatchTarget, watch_catalogs};
use crate::i18n::route_policy::RouteLocaleRule;
use crate::i18n::sites::{
    SiteCatalogRegistry, SiteCatalogSource, load_site_catalogs, site_catalog_dirs,
};
use crate::i18n::validation::validation_messages;
use crate::i18n::{I18nConfig, LanguageSetup};
use kxed_core::command::CommandProcess;
use kxed_core::crypto::AppConfig;
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginResult, PluginRun, ProcessLocalProbe,
};
use kxed_i18n::{Catalog, LOCALE_COOKIE};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

#[cfg(feature = "i18n-db")]
use kxed_core::plugin::PluginError;

#[cfg(feature = "i18n-db")]
use crate::i18n::db::{
    I18nTables, TranslationStore, translations_migrations, translations_migrations_for,
    translations_migrations_unchecked,
};
#[cfg(feature = "i18n-db")]
use crate::seaorm::SeaOrmPlugin;
#[cfg(feature = "i18n-db")]
use crate::seaorm::sea_orm_migration::MigrationTrait;
#[cfg(feature = "i18n-db")]
use kxed_i18n::I18nError;
#[cfg(feature = "i18n-db")]
use kxed_runtime::event::EventPlugin;

pub struct I18nCapability;

impl PluginCapability for I18nCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("I18nPlugin::new(...)", "i18n"),
    );
}

/// 从 `i18n.dir` 或内存加载 Fluent 词库。启动时提供 [`I18n`](crate::i18n::I18n) 和供 `RequestLanguage` 读取的 [`LanguageSetup`]。
/// `ValidationMessages` 负责翻译 `Valid<..>` 的字段错误。
#[derive(Default)]
pub struct I18nPlugin {
    source: PluginCatalogSource,
    sites: BTreeMap<String, SiteCatalogSource>,
    pub(crate) route_rules: Vec<RouteLocaleRule>,
    #[cfg(feature = "i18n-db")]
    database_overrides: bool,
    #[cfg(feature = "i18n-db")]
    translation_store: Option<Arc<dyn TranslationStore>>,
    #[cfg(feature = "i18n-db")]
    tables: Option<I18nTables>,
    #[cfg(feature = "i18n-db")]
    tables_error: Option<String>,
}

impl I18nPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// 一步声明默认语言与支持语言列表，常配合 [`Self::with_bundle`] / [`Self::with_bundles`] 链式挂载。
    #[must_use]
    pub fn with_locales(
        default_locale: impl Into<String>,
        supported: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self::new()
            .with_default_locale(default_locale)
            .with_supported_locales(supported)
    }

    /// 覆盖配置中的默认语言（如 `"zh-CN"`）。
    #[must_use]
    pub fn with_default_locale(mut self, locale: impl Into<String>) -> Self {
        let locale = locale.into();
        if !locale.trim().is_empty() {
            self.source.default_locale = Some(locale);
        }
        self
    }

    /// 覆盖配置中的支持语言列表。
    #[must_use]
    pub fn with_supported_locales(
        mut self,
        locales: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        let list: Vec<String> = locales
            .into_iter()
            .map(Into::into)
            .filter(|tag| !tag.trim().is_empty())
            .collect();
        if !list.is_empty() {
            self.source.supported = Some(list);
        }
        self
    }

    /// 显式指定 Fluent 词库目录（覆盖 `i18n.dir`）。
    #[must_use]
    pub fn with_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        let dir = dir.into();
        if !dir.as_os_str().is_empty() {
            self.source.dir = Some(dir);
        }
        self
    }

    /// 声明式挂载一条内嵌 FTL 词库（如 `include_str!`）；同语言多次调用会自动合并。
    /// 仅挂载内存 bundle 且未调用 [`Self::with_dir`] 时，不再要求磁盘存在 `i18n.dir` 目录。
    #[must_use]
    pub fn with_bundle(mut self, locale: impl Into<String>, ftl: impl Into<String>) -> Self {
        self.source.bundles.push((locale.into(), ftl.into()));
        self
    }

    /// 批量声明式挂载 `(locale, ftl)` 内存词库。
    #[must_use]
    pub fn with_bundles<L, F>(mut self, bundles: impl IntoIterator<Item = (L, F)>) -> Self
    where
        L: Into<String>,
        F: Into<String>,
    {
        self.source.bundles.extend(
            bundles
                .into_iter()
                .map(|(locale, ftl)| (locale.into(), ftl.into())),
        );
        self
    }

    /// 为指定站点词库域绑定独立的 FTL 目录（覆盖配置文件中的 `[i18n.sites.<catalog_name>]`）；未命中 key 自动回退全局词库。
    #[must_use]
    pub fn with_site_dir(
        mut self,
        catalog_name: impl Into<String>,
        dir: impl Into<PathBuf>,
    ) -> Self {
        let name = catalog_name.into();
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            self.sites
                .insert(trimmed.to_owned(), SiteCatalogSource::Dir(dir.into()));
        }
        self
    }

    /// 为指定站点词库域直接绑定内存中的 [`Catalog`]（适用于嵌入式或测试词库）；未命中 key 自动回退全局词库。
    #[must_use]
    pub fn with_site_catalog(mut self, catalog_name: impl Into<String>, catalog: Catalog) -> Self {
        let name = catalog_name.into();
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            self.sites.insert(
                trimmed.to_owned(),
                SiteCatalogSource::Catalog(Arc::new(catalog)),
            );
        }
        self
    }

    /// 开启数据库动态覆盖翻译：启动时从动态翻译表加载覆盖层，写入变更后通过 Fabric 广播全节点刷新，并按 `i18n.db.refresh_interval` 定期轮询。
    #[cfg(feature = "i18n-db")]
    #[cfg_attr(docsrs, doc(cfg(feature = "i18n-db")))]
    #[must_use]
    pub fn with_database_overrides(mut self) -> Self {
        self.database_overrides = true;
        self
    }

    /// 注入自定义动态翻译存储实现（如内存、Redis 或业务分表），自动启用动态覆盖层且不再要求 `SeaOrmPlugin`。
    #[cfg(feature = "i18n-db")]
    #[cfg_attr(docsrs, doc(cfg(feature = "i18n-db")))]
    #[must_use]
    pub fn with_translation_store(mut self, store: Arc<dyn TranslationStore>) -> Self {
        self.database_overrides = true;
        self.translation_store = Some(store);
        self
    }

    /// 为默认 SQL 动态翻译表指定统一前缀（如 `"app"` 或 `"app_"` -> `app_translations`）。
    #[cfg(feature = "i18n-db")]
    #[cfg_attr(docsrs, doc(cfg(feature = "i18n-db")))]
    #[must_use]
    pub fn with_table_prefix(mut self, prefix: impl AsRef<str>) -> Self {
        match I18nTables::with_prefix(prefix.as_ref()) {
            Ok(tables) => {
                self.tables = Some(tables);
                self.tables_error = None;
            }
            Err(error) => {
                self.tables_error = Some(error.to_string());
            }
        }
        self
    }

    /// 显式覆写默认 SQL 动态翻译表名配置。
    #[cfg(feature = "i18n-db")]
    #[cfg_attr(docsrs, doc(cfg(feature = "i18n-db")))]
    #[must_use]
    pub fn with_tables(mut self, tables: I18nTables) -> Self {
        match tables.validate() {
            Ok(()) => {
                self.tables = Some(tables);
                self.tables_error = None;
            }
            Err(error) => {
                self.tables_error = Some(error.to_string());
            }
        }
        self
    }

    /// 默认 `kxed_translations` 表的迁移，供应用并入自己的 `Migrator::migrations()`。
    #[cfg(feature = "i18n-db")]
    #[cfg_attr(docsrs, doc(cfg(feature = "i18n-db")))]
    pub fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        translations_migrations()
    }

    /// 指定 [`I18nTables`] 的动态翻译表迁移，供应用并入自己的 `Migrator::migrations()`。
    #[cfg(feature = "i18n-db")]
    #[cfg_attr(docsrs, doc(cfg(feature = "i18n-db")))]
    pub fn migrations_for(tables: I18nTables) -> Result<Vec<Box<dyn MigrationTrait>>, I18nError> {
        translations_migrations_for(tables)
    }
}

impl Plugin for I18nPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<I18nCapability>();
        #[cfg(feature = "i18n-db")]
        if self.database_overrides {
            if self.translation_store.is_none() {
                declaration.require::<SeaOrmPlugin>();
                #[cfg(feature = "seaorm-migration")]
                if self.tables_error.is_none() {
                    let tables = self.tables.clone().unwrap_or_default();
                    declaration.publish(crate::seaorm::PluginMigrations::new(
                        "i18n",
                        crate::seaorm::PRIORITY_PLUGIN,
                        move || translations_migrations_unchecked(tables.clone()),
                    ));
                }
            }
            declaration.after::<EventPlugin>();
        }
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        #[cfg(feature = "i18n-db")]
        if let Some(error) = &self.tables_error {
            return Err(PluginError::config(error.clone()));
        }
        let config = probe.config::<I18nConfig>()?;
        self.source.load(&config)?;
        load_site_catalogs(&config, &self.sites).map(drop)
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<I18nConfig>()?;
        load_from_dir(&config, &config.dir)?;
        load_site_catalogs(&config, &BTreeMap::new()).map(drop)
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.register_trace_contributor(Arc::new(crate::i18n::trace::I18nTraceContributor))?;
        let config = ctx.config::<I18nConfig>()?;
        let app = ctx.config::<AppConfig>()?;
        let cookie_name = resolve_cookie_name(&config, &app);
        let i18n = ctx.provide(self.source.load(&config)?)?;
        let site_catalogs = load_site_catalogs(&config, &self.sites)?;
        let registry = SiteCatalogRegistry::new(site_catalogs);
        ctx.provide(
            LanguageSetup::from(&*i18n)
                .with_cookie_name(cookie_name.clone())
                .with_negotiation(config.negotiation)
                .with_site_catalogs(registry.map().clone())
                .with_route_locale_rules(self.route_rules.clone()),
        )?;
        let registry = ctx.provide(registry)?;
        ctx.provide(validation_messages(
            i18n.clone(),
            cookie_name,
            config.negotiation,
        ))?;
        if config.auto_reload && !CommandProcess::is_active(&ctx.app_state()) {
            let mut targets = Vec::new();
            if let Some(dir) = self.source.disk_dir(&config) {
                targets.push(WatchTarget {
                    name: "default".to_owned(),
                    dir,
                    catalog: i18n.shared_catalog(),
                    bundles: self.source.bundles.clone(),
                });
            }
            for (name, dir) in site_catalog_dirs(&config, &self.sites) {
                if let Some(catalog) = registry.get(&name) {
                    targets.push(WatchTarget {
                        name,
                        dir,
                        catalog,
                        bundles: Vec::new(),
                    });
                }
            }
            if !targets.is_empty() {
                ctx.spawn(
                    "i18n-auto-reload",
                    watch_catalogs(targets, ctx.stop_token()),
                )?;
            }
        }
        #[cfg(feature = "i18n-db")]
        if self.database_overrides {
            self.start_database_overrides(&ctx, &config, i18n).await?;
        }
        Ok(())
    }
}

pub(crate) fn resolve_cookie_name(config: &I18nConfig, app: &AppConfig) -> String {
    config
        .cookie_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            if app.cookie_prefix().is_some() {
                app.cookie_name("locale")
            } else {
                LOCALE_COOKIE.to_owned()
            }
        })
}
