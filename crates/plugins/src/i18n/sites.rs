use crate::i18n::{I18nConfig, LanguageSetup, NotificationLocale, RenderedNotification};
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_i18n::{load_dir, Catalog, I18n, Locale, MessageArg, TextDirection};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

/// 代码级站点词库覆盖来源（`I18nPlugin::with_site_dir` / `with_site_catalog`）。
pub(crate) enum SiteCatalogSource {
    Dir(PathBuf),
    Catalog(Arc<Catalog>),
}

/// 进程内按站点词库域索引的分层目录注册表，供 `AppCtxI18n` 与模板桥接查询。
#[derive(Clone, Debug, Default)]
pub(crate) struct SiteCatalogRegistry {
    catalogs: BTreeMap<String, Arc<Catalog>>,
}

impl SiteCatalogRegistry {
    pub(crate) fn new(catalogs: BTreeMap<String, Arc<Catalog>>) -> Self {
        Self { catalogs }
    }

    pub(crate) fn get(&self, name: &str) -> Option<Arc<Catalog>> {
        self.catalogs.get(name).cloned()
    }

    pub(crate) fn map(&self) -> &BTreeMap<String, Arc<Catalog>> {
        &self.catalogs
    }
}

/// 站点感知的翻译句柄：优先查询站点专属词库，未命中自动回退全局公共词库（含 `i18n-db` 动态覆盖层）。
#[derive(Clone, Debug)]
pub struct SiteI18n {
    base: Arc<I18n>,
    site: Option<Arc<Catalog>>,
    catalog_name: Option<String>,
}

impl SiteI18n {
    pub(crate) fn new(
        base: Arc<I18n>,
        site: Option<Arc<Catalog>>,
        catalog_name: Option<String>,
    ) -> Self {
        Self {
            base,
            site,
            catalog_name,
        }
    }

    /// 当前绑定的站点词库域名称；未指定站点词库时为 `None`。
    pub fn catalog_name(&self) -> Option<&str> {
        self.catalog_name.as_deref()
    }

    pub fn default_locale(&self) -> &Locale {
        self.base.default_locale()
    }

    pub fn supported(&self) -> &[Locale] {
        self.base.supported()
    }

    /// 按站点优先、全局回退的顺序查询文案；都未命中时返回 key 本身并计入缺 key 指标。
    pub fn t(&self, locale: &Locale, key: &str) -> String {
        self.t_with(locale, key, &[])
    }

    /// 按站点优先、全局回退的顺序带参数格式化文案；都未命中时返回 key 本身并计入缺 key 指标。
    pub fn t_with(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> String {
        lookup_layered_message(
            self.base.catalog(),
            self.site.as_deref(),
            locale,
            self.base.default_locale(),
            key,
            args,
        )
    }

    /// 可选 key 查找：站点优先、全局回退，都未命中返回 `None` 且不计入缺 key 指标。
    pub fn get(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> Option<String> {
        lookup_layered_get(
            self.base.catalog(),
            self.site.as_deref(),
            locale,
            self.base.default_locale(),
            key,
            args,
        )
    }

    /// 返回指定语言的排版方向（LTR/RTL），便于向异步通知或模板透传。
    pub fn direction(&self, locale: &Locale) -> TextDirection {
        locale.direction()
    }

    /// 为异步通知（短信/邮件/推送）解析目标语言与排版方向：优先用户 `preferred_locale`，其次请求兜底与默认语言。
    pub fn resolve_notification_locale(
        &self,
        preferred_locale: Option<&str>,
        request_fallback: Option<&Locale>,
    ) -> NotificationLocale {
        NotificationLocale::from_site_i18n(self, preferred_locale, request_fallback)
    }

    /// 渲染多语言异步通知主题与正文，并随结果透传目标语言与 RTL/LTR `TextDirection`。
    pub fn render_notification(
        &self,
        target: &NotificationLocale,
        subject_key: &str,
        body_key: &str,
        args: &[(&str, MessageArg)],
    ) -> RenderedNotification {
        let locale = target.locale();
        RenderedNotification {
            locale: locale.clone(),
            direction: target.direction(),
            subject: self.t_with(locale, subject_key, args),
            body: self.t_with(locale, body_key, args),
        }
    }

    /// 仅渲染多语言异步通知正文（适用于短信或纯文本推送）。
    pub fn render_notification_body(
        &self,
        target: &NotificationLocale,
        body_key: &str,
        args: &[(&str, MessageArg)],
    ) -> String {
        self.t_with(target.locale(), body_key, args)
    }
}

/// 沿 `[locale, fallback, en]` 逐语言先查站点专属词库再查全局基础词库（含 `i18n-db` 覆盖层），避免回退语言抢占目标语言。
pub(crate) fn lookup_layered_get(
    base: &Catalog,
    site: Option<&Catalog>,
    locale: &Locale,
    fallback: &Locale,
    key: &str,
    args: &[(&str, MessageArg)],
) -> Option<String> {
    let english = Locale::en();
    let mut tried: Vec<&Locale> = Vec::with_capacity(3);
    for candidate in [locale, fallback, &english] {
        if tried.contains(&candidate) {
            continue;
        }
        tried.push(candidate);
        if let Some(site_catalog) = site {
            if let Some(text) = site_catalog.get_exact(candidate, key, args) {
                return Some(text);
            }
        }
        if let Some(text) = base.get_exact(candidate, key, args) {
            return Some(text);
        }
    }
    None
}

/// 分层查词并在全链未命中时委托 `base.message_with` 记录 miss 指标并返回原 key。
pub(crate) fn lookup_layered_message(
    base: &Catalog,
    site: Option<&Catalog>,
    locale: &Locale,
    fallback: &Locale,
    key: &str,
    args: &[(&str, MessageArg)],
) -> String {
    if let Some(text) = lookup_layered_get(base, site, locale, fallback, key, args) {
        return text;
    }
    base.message_with(locale, key, args)
}

/// 加载并合并配置文件 `[i18n.sites.<catalog>]` 与代码级 `with_site_dir` / `with_site_catalog` 站点词库。
pub(crate) fn load_site_catalogs(
    config: &I18nConfig,
    overrides: &BTreeMap<String, SiteCatalogSource>,
) -> PluginResult<BTreeMap<String, Arc<Catalog>>> {
    let mut catalogs = BTreeMap::new();
    for (name, site_cfg) in &config.sites {
        if overrides.contains_key(name) {
            continue;
        }
        if let Some(dir) = &site_cfg.dir {
            catalogs.insert(name.clone(), Arc::new(load_site_dir(name, dir)?));
        }
    }
    for (name, source) in overrides {
        let catalog = match source {
            SiteCatalogSource::Dir(dir) => Arc::new(load_site_dir(name, dir)?),
            SiteCatalogSource::Catalog(catalog) => Arc::clone(catalog),
        };
        catalogs.insert(name.clone(), catalog);
    }
    Ok(catalogs)
}

/// 收集由磁盘目录加载的站点词库路径，供开发态 `i18n.auto_reload` 监听热重载。
pub(crate) fn site_catalog_dirs(
    config: &I18nConfig,
    overrides: &BTreeMap<String, SiteCatalogSource>,
) -> Vec<(String, PathBuf)> {
    let mut dirs = Vec::new();
    for (name, site_cfg) in &config.sites {
        if overrides.contains_key(name) {
            continue;
        }
        if let Some(dir) = &site_cfg.dir {
            dirs.push((name.clone(), dir.clone()));
        }
    }
    for (name, source) in overrides {
        if let SiteCatalogSource::Dir(dir) = source {
            dirs.push((name.clone(), dir.clone()));
        }
    }
    dirs
}

fn load_site_dir(name: &str, dir: &std::path::Path) -> PluginResult<Catalog> {
    let failed = |error: &dyn std::fmt::Display| {
        PluginError::message(format!(
            "i18n: site catalog `{name}` at {} failed to load: {error}",
            dir.display()
        ))
    };
    let catalog = load_dir(dir).map_err(|error| failed(&error))?.build();
    if catalog.is_empty() {
        return Err(failed(&"the directory has no <locale>/*.ftl catalogs"));
    }
    Ok(catalog)
}

/// 将前置 `SiteLocalePolicy` 解析为路径强语言或独立路由组支持集边界，支持路由组按需覆盖全局 `i18n.supported`。
pub(crate) fn resolve_site_locale(
    setup: &LanguageSetup,
    locale_policy: Option<&kxed_web_site::SiteLocalePolicy>,
) -> (Option<String>, Option<Vec<Locale>>, Option<Locale>) {
    let Some(locale_policy) = locale_policy else {
        return (None, None, None);
    };
    let parsed_default = locale_policy
        .default_locale
        .as_deref()
        .and_then(|tag| Locale::parse(tag).ok());
    let mut parsed_supported = Vec::new();
    for tag in &locale_policy.supported_locales {
        if let Ok(locale) = Locale::parse(tag) {
            if !parsed_supported.contains(&locale) {
                parsed_supported.push(locale);
            }
        }
    }
    // 单语言策略（如 `Router::localized_routes` 或锁定后台为 `zh-CN`）作为最高优先级强锁定语言接入协商。
    if parsed_supported.len() == 1
        && parsed_default
            .as_ref()
            .is_none_or(|default| default == &parsed_supported[0])
    {
        let only = parsed_supported[0].clone();
        return (
            Some(only.as_str().to_owned()),
            Some(vec![only.clone()]),
            Some(only),
        );
    }
    let site_supported = (!parsed_supported.is_empty()).then_some(parsed_supported);
    let effective_supported = site_supported
        .as_deref()
        .unwrap_or_else(|| setup.supported());
    let site_default = parsed_default
        .filter(|locale| effective_supported.contains(locale))
        .or_else(|| {
            site_supported.as_ref().map(|supported| {
                if supported.contains(setup.default_locale()) {
                    setup.default_locale().clone()
                } else {
                    supported[0].clone()
                }
            })
        });
    (None, site_supported, site_default)
}
