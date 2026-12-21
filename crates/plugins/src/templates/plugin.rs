use crate::templates::error_pages::ErrorPages;
use crate::templates::render::EnvSetup;
use crate::templates::request_ctx::ContextExtender;
use crate::templates::sites::{
    build_site_entries, check_site_dirs, BaseOrigin, SiteTemplateOverride,
};
use crate::templates::{EmbeddedTemplates, Templates, TemplatesConfig};
use axum::extract::Request;
use axum::middleware::{from_fn, Next};
#[cfg(feature = "templates-autoreload")]
use kxed_core::plugin::PluginStop;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginResult,
    PluginRun, ProcessLocalProbe,
};
use kxed_core::AppCtx;
use minijinja::Environment;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

pub struct TemplatesCapability;

impl PluginCapability for TemplatesCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("TemplatesPlugin::new(...)", "templates"),
    );
}

/// 从 `templates.dir` 或嵌入式模板集合加载 MiniJinja 模板，start 时提供 [`Templates`]。
#[derive(Default)]
pub struct TemplatesPlugin {
    setup: Option<EnvSetup>,
    error_pages: Option<String>,
    embedded: Option<EmbeddedTemplates>,
    asset_manifest: Option<Arc<kxed_web_site::AssetManifest>>,
    sites: BTreeMap<String, SiteTemplateOverride>,
    context_extenders: Vec<ContextExtender>,
    #[cfg(feature = "templates-autoreload")]
    watches: Vec<Arc<crate::templates::fingerprint::Watch>>,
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

    /// 配置静态嵌入式模板源（单二进制部署）；磁盘 `templates.dir` 不存在或未开启 `autoreload` 时直接从内存加载。
    #[must_use]
    pub fn with_embedded(mut self, entries: &'static [(&'static str, &'static str)]) -> Self {
        self.embedded = Some(EmbeddedTemplates::from_static(entries));
        self
    }

    /// 从任意键值对集合配置嵌入式模板源；加载与热重载优先级规则同 [`TemplatesPlugin::with_embedded`]。
    #[must_use]
    pub fn with_embedded_map<K, V>(mut self, entries: impl IntoIterator<Item = (K, V)>) -> Self
    where
        K: Into<String>,
        V: Into<String>,
    {
        self.embedded = Some(EmbeddedTemplates::from_map(entries));
        self
    }

    /// 直接传入已构造的 [`EmbeddedTemplates`] 集合。
    #[must_use]
    pub fn with_embedded_templates(mut self, embedded: EmbeddedTemplates) -> Self {
        self.embedded = Some(embedded);
        self
    }

    /// 注册静态资源指纹表，供内建函数 `asset_url(path)` 在未接入 HTTP 静态挂载时作为回退查表。
    #[must_use]
    pub fn with_asset_manifest(mut self, manifest: kxed_web_site::AssetManifest) -> Self {
        self.asset_manifest = Some(Arc::new(manifest));
        self
    }

    /// 注册请求级上下文扩展器：每次经 `AppCtxTemplates` 渲染前按 `&AppCtx` 向 `kxed` 命名空间追加键值；调用方显式键始终优先。
    #[must_use]
    pub fn with_request_context<F>(mut self, extender: F) -> Self
    where
        F: Fn(&AppCtx, &mut Map<String, Value>) + Send + Sync + 'static,
    {
        self.context_extenders.push(Arc::new(extender));
        self
    }

    /// `Accept` 首选 `text/html` 的请求得到非 HTML 的 4xx、5xx 时，换成 `<dir>/<status>.html` 渲染的页面，没有时取 `<dir>/4xx.html` 或 `<dir>/5xx.html`；模板拿到 `status`、`code` 与 `request_id`，拿不到 `AppErr` 的 message。模板缺失或渲染失败时发出原响应，每个状态码写一次 warn。
    #[must_use]
    pub fn with_error_pages(mut self, dir: impl Into<String>) -> Self {
        self.error_pages = Some(dir.into());
        self
    }

    /// 为指定站点命名空间绑定独立模板目录（覆盖 `[templates.sites.<namespace>].dir`），共享全局过滤器与内建函数。
    #[must_use]
    pub fn with_site_dir(mut self, namespace: impl Into<String>, dir: impl Into<PathBuf>) -> Self {
        let ns = namespace.into();
        let trimmed = ns.trim();
        if !trimmed.is_empty() {
            self.sites.entry(trimmed.to_owned()).or_default().dir = Some(dir.into());
        }
        self
    }

    /// 为指定站点命名空间绑定嵌入式模板集合，共享全局过滤器与内建函数。
    #[must_use]
    pub fn with_site_embedded(
        mut self,
        namespace: impl Into<String>,
        embedded: EmbeddedTemplates,
    ) -> Self {
        let ns = namespace.into();
        let trimmed = ns.trim();
        if !trimmed.is_empty() {
            self.sites.entry(trimmed.to_owned()).or_default().embedded = Some(embedded);
        }
        self
    }

    /// 控制指定站点命名空间模板未命中时是否回退到基础模板目录（覆盖 `[templates.sites.<namespace>].fallback_to_default`）。
    #[must_use]
    pub fn with_site_fallback(mut self, namespace: impl Into<String>, fallback: bool) -> Self {
        let ns = namespace.into();
        let trimmed = ns.trim();
        if !trimmed.is_empty() {
            self.sites
                .entry(trimmed.to_owned())
                .or_default()
                .fallback_to_default = Some(fallback);
        }
        self
    }
}

impl Plugin for TemplatesPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<TemplatesCapability>();
        #[cfg(feature = "i18n")]
        declaration.after::<crate::i18n::I18nPlugin>();
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.register_trace_contributor(Arc::new(crate::templates::trace::TemplatesTraceContributor))
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<TemplatesConfig>()?;
        if self.embedded.is_none() {
            template_dir(&config)?;
        }
        check_site_dirs(&config, &self.sites)?;
        autoreload_supported(&config)
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<TemplatesConfig>()?;
        template_dir(&config)?;
        check_site_dirs(&config, &BTreeMap::new())?;
        autoreload_supported(&config)
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<TemplatesConfig>()?;
        if let Some(manifest) = &self.asset_manifest {
            if ctx
                .app_state()
                .get::<kxed_web_site::AssetManifest>()
                .is_none()
            {
                ctx.provide((**manifest).clone())?;
            }
        }
        let setup = compose_env_setup(self.setup.clone(), self.asset_manifest.clone());
        let (templates, base_origin) = match (&self.embedded, config.autoreload) {
            (Some(embedded), false) => (
                Templates::embedded(embedded, setup.as_ref()),
                BaseOrigin::Embedded(embedded.clone()),
            ),
            (Some(embedded), true) => match template_dir(&config) {
                Ok(dir) => (reloading(dir.clone(), setup.clone())?, BaseOrigin::Dir(dir)),
                Err(_) => (
                    Templates::embedded(embedded, setup.as_ref()),
                    BaseOrigin::Embedded(embedded.clone()),
                ),
            },
            (None, true) => {
                let dir = template_dir(&config)?;
                (reloading(dir.clone(), setup.clone())?, BaseOrigin::Dir(dir))
            }
            (None, false) => {
                let dir = template_dir(&config)?;
                (Templates::fixed(&dir, setup.as_ref()), BaseOrigin::Dir(dir))
            }
        };
        #[cfg(feature = "templates-autoreload")]
        let base_watch = templates.watch().cloned();
        let site_entries = build_site_entries(
            &config,
            &self.sites,
            &base_origin,
            #[cfg(feature = "templates-autoreload")]
            base_watch,
            setup.as_ref(),
        )?;
        let has_sites = !site_entries.is_empty();
        let templates = templates
            .with_sites(site_entries)
            .with_context_extenders(self.context_extenders.clone());
        #[cfg(feature = "templates-autoreload")]
        {
            self.watches = templates.all_watches();
        }
        ctx.provide(templates)?;
        ctx.http_request_hook(|graphs| {
            let layer = from_fn(crate::templates::request_ctx::middleware);
            graphs.map_main(|router| router.layer(layer))
        })?;
        if self.error_pages.is_some() || has_sites {
            let pages = Arc::new(ErrorPages::new(
                self.error_pages.as_deref(),
                ctx.require_state::<Templates>()?,
            ));
            ctx.http_transform(HttpStage::ErrorPages, move |graphs| {
                let layer = from_fn(move |request: Request, next: Next| {
                    ErrorPages::layer(pages.clone(), request, next)
                });
                graphs.map_main(|router| router.layer(layer))
            })?;
        }
        Ok(())
    }

    #[cfg(feature = "templates-autoreload")]
    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        // stop 要等监视线程做完正在进行的目录扫描，不能占住 async worker。
        let watches = std::mem::take(&mut self.watches);
        if !watches.is_empty() {
            tokio::task::spawn_blocking(move || {
                for watch in watches {
                    watch.stop();
                }
            })
            .await
            .map_err(|error| {
                PluginError::message(format!("templates: the watch stop task failed: {error}"))
            })?;
        }
        Ok(())
    }
}

fn compose_env_setup(
    user_setup: Option<EnvSetup>,
    manifest: Option<Arc<kxed_web_site::AssetManifest>>,
) -> Option<EnvSetup> {
    let Some(manifest) = manifest else {
        return user_setup;
    };
    Some(Arc::new(move |env: &mut Environment<'static>| {
        let fallback = Arc::clone(&manifest);
        env.add_function("asset_url", move |path: &str| {
            crate::templates::builtins::asset_url_with_fallback(path, Some(&fallback))
        });
        if let Some(setup) = &user_setup {
            setup(env);
        }
    }))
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
    if config.autoreload && !cfg!(feature = "templates-autoreload") {
        return Err(PluginError::message(AUTORELOAD_FEATURE));
    }
    Ok(())
}

pub(crate) const AUTORELOAD_FEATURE: &str = "templates: templates.autoreload = true needs the kxed feature `templates-autoreload` (kxed-plugins feature `templates-autoreload`)";

#[cfg(feature = "templates-autoreload")]
fn reloading(dir: PathBuf, setup: Option<EnvSetup>) -> PluginResult<Templates> {
    let templates = Templates::reloading(dir, setup).map_err(|error| {
        PluginError::message(format!("templates: autoreload environment: {error}"))
    })?;
    tracing::warn!(
        recheck_ms = crate::templates::fingerprint::RECHECK.as_millis() as u64,
        "templates.autoreload is on: a background thread rescans the template directory at every recheck interval and renders run one at a time; use it only in development"
    );
    Ok(templates)
}

#[cfg(not(feature = "templates-autoreload"))]
fn reloading(_dir: PathBuf, _setup: Option<EnvSetup>) -> PluginResult<Templates> {
    Err(PluginError::message(AUTORELOAD_FEATURE))
}
