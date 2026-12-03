use crate::i18n::validation::validation_messages;
use crate::i18n::{I18nConfig, LanguageSetup};
use kxed_core::crypto::{format_cookie_name, AppConfig};
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    ProcessLocalProbe,
};
use kxed_i18n::{load_dir, I18n, LOCALE_COOKIE};

#[cfg(feature = "i18n-db")]
use crate::i18n::db::{refresh_loop, translations_migrations, DynamicTranslations};
#[cfg(feature = "i18n-db")]
use crate::seaorm::sea_orm::DatabaseConnection;
#[cfg(feature = "i18n-db")]
use crate::seaorm::sea_orm_migration::MigrationTrait;
#[cfg(feature = "i18n-db")]
use crate::seaorm::SeaOrmPlugin;
#[cfg(feature = "i18n-db")]
use kxed_core::command::CommandProcess;
#[cfg(feature = "i18n-db")]
use kxed_runtime::event::{EventPlugin, EventService};
#[cfg(feature = "i18n-db")]
use std::sync::Arc;

pub struct I18nCapability;

impl PluginCapability for I18nCapability {}

/// 从 `i18n.dir` 加载 Fluent 目录，start 时提供 [`I18n`]、`RequestLanguage` 读的 [`LanguageSetup`] 与改写 `Valid<..>` 字段文案的 `ValidationMessages`；目录缺失或为空、FTL 有错、`i18n.supported` 里的语言缺目录都让启动失败。
#[derive(Default)]
pub struct I18nPlugin {
    #[cfg(feature = "i18n-db")]
    database_overrides: bool,
}

impl I18nPlugin {
    pub fn new() -> Self {
        Self::default()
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
        }
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<I18nConfig>()?;
        load(&config).map(drop)
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<I18nConfig>()?;
        let app = ctx.config::<AppConfig>()?;
        let cookie_name = app.cookie_prefix().map_or_else(
            || LOCALE_COOKIE.to_owned(),
            |prefix| format_cookie_name(Some(&prefix), "locale"),
        );
        let i18n = ctx.provide(load(&config)?)?;
        ctx.provide(LanguageSetup::from(&*i18n).with_cookie_name(cookie_name.clone()))?;
        ctx.provide(validation_messages(i18n.clone(), cookie_name))?;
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
