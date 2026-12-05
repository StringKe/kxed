use crate::i18n::reload::{watch_catalogs, WatchTarget};
use crate::i18n::sites::{
    load_site_catalogs, site_catalog_dirs, SiteCatalogRegistry, SiteCatalogSource,
};
use crate::i18n::validation::validation_messages;
use crate::i18n::{I18nConfig, LanguageSetup};
use kxed_core::command::CommandProcess;
use kxed_core::crypto::AppConfig;
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    ProcessLocalProbe,
};
use kxed_i18n::{load_dir, Catalog, I18n, LOCALE_COOKIE};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

#[cfg(feature = "i18n-db")]
use crate::i18n::db::{refresh_loop, translations_migrations, DynamicTranslations};
#[cfg(feature = "i18n-db")]
use crate::seaorm::sea_orm::DatabaseConnection;
#[cfg(feature = "i18n-db")]
use crate::seaorm::sea_orm_migration::MigrationTrait;
#[cfg(feature = "i18n-db")]
use crate::seaorm::SeaOrmPlugin;
#[cfg(feature = "i18n-db")]
use kxed_runtime::event::{EventPlugin, EventService};

pub struct I18nCapability;

impl PluginCapability for I18nCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("I18nPlugin::new(...)", "i18n"),
    );
}

/// 从 `i18n.dir` 加载 Fluent 目录，start 时提供 [`I18n`]、`RequestLanguage` 读的 [`LanguageSetup`] 与改写 `Valid<..>` 字段文案的 `ValidationMessages`；目录缺失或为空、FTL 有错、`i18n.supported` 里的语言缺目录都让启动失败。
#[derive(Default)]
pub struct I18nPlugin {
    sites: BTreeMap<String, SiteCatalogSource>,
    #[cfg(feature = "i18n-db")]
    database_overrides: bool,
}

impl I18nPlugin {
    pub fn new() -> Self {
        Self::default()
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

    /// 开启数据库动态覆盖翻译：启动时从 `kxed_translations` 表加载覆盖层，写入变更后通过 Fabric 广播全节点刷新并按 `i18n.db.refresh_interval` 兜底轮询。
    #[cfg(feature = "i18n-db")]
    #[cfg_attr(docsrs, doc(cfg(feature = "i18n-db")))]
    #[must_use]
    pub fn with_database_overrides(mut self) -> Self {
        self.database_overrides = true;
        self
    }

    /// `kxed_translations` 表的迁移，供应用并入自己的 `Migrator::migrations()`。
    #[cfg(feature = "i18n-db")]
    #[cfg_attr(docsrs, doc(cfg(feature = "i18n-db")))]
    pub fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        translations_migrations()
    }
}

impl Plugin for I18nPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<I18nCapability>();
        #[cfg(feature = "i18n-db")]
        if self.database_overrides {
            declaration.require::<SeaOrmPlugin>();
            declaration.after::<EventPlugin>();
            #[cfg(feature = "seaorm-migration")]
            declaration.publish(crate::seaorm::PluginMigrations::new(
                "i18n",
                crate::seaorm::PRIORITY_PLUGIN,
                Self::migrations,
            ));
        }
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<I18nConfig>()?;
        load(&config)?;
        load_site_catalogs(&config, &self.sites).map(drop)
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<I18nConfig>()?;
        load(&config)?;
        load_site_catalogs(&config, &BTreeMap::new()).map(drop)
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<I18nConfig>()?;
        let app = ctx.config::<AppConfig>()?;
        let cookie_name = resolve_cookie_name(&config, &app);
        let i18n = ctx.provide(load(&config)?)?;
        let site_catalogs = load_site_catalogs(&config, &self.sites)?;
        let registry = SiteCatalogRegistry::new(site_catalogs);
        ctx.provide(
            LanguageSetup::from(&*i18n)
                .with_cookie_name(cookie_name.clone())
                .with_negotiation(config.negotiation)
                .with_site_catalogs(registry.map().clone()),
        )?;
        let registry = ctx.provide(registry)?;
        ctx.provide(validation_messages(
            i18n.clone(),
            cookie_name,
            config.negotiation,
        ))?;
        if config.auto_reload && !CommandProcess::is_active(&ctx.app_state()) {
            let mut targets = vec![WatchTarget {
                name: "default".to_owned(),
                dir: config.dir.clone(),
                catalog: i18n.shared_catalog(),
            }];
            for (name, dir) in site_catalog_dirs(&config, &self.sites) {
                if let Some(catalog) = registry.get(&name) {
                    targets.push(WatchTarget { name, dir, catalog });
                }
            }
            ctx.spawn(
                "i18n-auto-reload",
                watch_catalogs(targets, ctx.stop_token()),
            )?;
        }
        #[cfg(feature = "i18n-db")]
        if self.database_overrides {
            self.start_database_overrides(&ctx, &config, i18n).await?;
        }
        Ok(())
    }
}

#[cfg(feature = "i18n-db")]
impl I18nPlugin {
    async fn start_database_overrides(
        &self,
        ctx: &PluginRun,
        config: &I18nConfig,
        i18n: Arc<I18n>,
    ) -> PluginResult {
        let db = ctx.require_state::<DatabaseConnection>()?;
        let events = ctx.app_state().get::<EventService>();
        let store = ctx.provide(DynamicTranslations::new(db, i18n, events))?;
        // 命令进程执行 `migrate up` 时表尚未建立，只暴露句柄而不启动首次读取与后台刷新。
        if CommandProcess::is_active(&ctx.app_state()) {
            return Ok(());
        }
        store.reload().await.map_err(|error| {
            PluginError::message(format!(
                "the dynamic translations table is missing or unreadable ({error}): put translations_migrations() or I18nPlugin::migrations() into the Migrator registered with SeaOrmPlugin, or run `migrate up`"
            ))
        })?;
        let reload = move || {
            let store = Arc::clone(&store);
            async move { store.reload().await }
        };
        ctx.spawn(
            "i18n-db-refresh",
            refresh_loop(reload, config.db.refresh_interval, ctx.stop_token()),
        )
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
    I18n::new(catalog, default, supported).map_err(|error| failed(&error))
}
