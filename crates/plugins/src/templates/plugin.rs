use crate::templates::error_pages::ErrorPages;
use crate::templates::render::EnvSetup;
use crate::templates::request_ctx::ContextExtender;
use crate::templates::{EmbeddedTemplates, Templates, TemplatesConfig};
use axum::extract::Request;
use axum::middleware::{from_fn, Next};
#[cfg(feature = "templates-autoreload")]
use kxed_core::plugin::PluginStop;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    ProcessLocalProbe,
};
use kxed_core::AppCtx;
use minijinja::Environment;
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::Arc;

pub struct TemplatesCapability;

impl PluginCapability for TemplatesCapability {}

/// 从 `templates.dir` 或嵌入式模板集合加载 MiniJinja 模板，start 时提供 [`Templates`]。
#[derive(Default)]
pub struct TemplatesPlugin {
    setup: Option<EnvSetup>,
    error_pages: Option<String>,
    embedded: Option<EmbeddedTemplates>,
    context_extenders: Vec<ContextExtender>,
    #[cfg(feature = "templates-autoreload")]
    watch: Option<Arc<crate::templates::fingerprint::Watch>>,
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
}

impl Plugin for TemplatesPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<TemplatesCapability>();
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<TemplatesConfig>()?;
        if self.embedded.is_none() {
            template_dir(&config)?;
        }
        autoreload_supported(&config)
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<TemplatesConfig>()?;
        template_dir(&config)?;
        autoreload_supported(&config)
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<TemplatesConfig>()?;
        let templates = match (&self.embedded, config.autoreload) {
            (Some(embedded), false) => Templates::embedded(embedded, self.setup.as_ref()),
            (Some(embedded), true) => match template_dir(&config) {
                Ok(dir) => reloading(dir, self.setup.clone())?,
                Err(_) => Templates::embedded(embedded, self.setup.as_ref()),
            },
            (None, true) => reloading(template_dir(&config)?, self.setup.clone())?,
            (None, false) => Templates::fixed(&template_dir(&config)?, self.setup.as_ref()),
        }
        .with_context_extenders(self.context_extenders.clone());
        #[cfg(feature = "templates-autoreload")]
        {
            self.watch = templates.watch().cloned();
        }
        ctx.provide(templates)?;
        ctx.http_transform(HttpStage::ApplicationHooks, |graphs| {
            let layer = from_fn(crate::templates::request_ctx::middleware);
            graphs.map_main(|router| router.layer(layer))
        })?;
        if let Some(dir) = &self.error_pages {
            let pages = Arc::new(ErrorPages::new(dir, ctx.require_state::<Templates>()?));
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
        if let Some(watch) = self.watch.take() {
            tokio::task::spawn_blocking(move || watch.stop())
                .await
                .map_err(|error| {
                    PluginError::message(format!("templates: the watch stop task failed: {error}"))
                })?;
        }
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
    if config.autoreload && !cfg!(feature = "templates-autoreload") {
        return Err(PluginError::message(AUTORELOAD_FEATURE));
    }
    Ok(())
}

const AUTORELOAD_FEATURE: &str = "templates: templates.autoreload = true needs the kxed feature `templates-autoreload` (kxed-plugins feature `templates-autoreload`)";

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

    #[cfg(feature = "templates-autoreload")]
    mod watch_thread {
        use crate::templates::{Templates, TemplatesCapability, TemplatesPlugin};
        use kxed_core::plugin::{Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun};
        use kxed_core::testing::{PluginHarness, EVENT_LIMIT};
        use std::sync::{Arc, Mutex};

        type Kept = Arc<Mutex<Option<Arc<Templates>>>>;

        /// 像应用一样把句柄存进自己的长寿命结构，再让启动失败。
        struct Keeper(Kept);

        impl Plugin for Keeper {
            fn declare(&self, declaration: &mut PluginDeclaration) {
                declaration.require_capability::<TemplatesCapability>();
            }

            async fn start(&mut self, ctx: PluginRun) -> PluginResult {
                *self.0.lock().unwrap() = Some(ctx.require_state::<Templates>()?);
                Err(PluginError::message("keeper startup failed"))
            }
        }

        fn harness(dir: &std::path::Path) -> PluginHarness {
            PluginHarness::new()
                .config_override("templates.dir", dir.display().to_string())
                .config_override("templates.autoreload", true)
        }

        fn finished(templates: &Templates) -> bool {
            templates
                .watch()
                .expect("autoreload watch")
                .thread_finished()
        }

        /// 停机后线程结束，与应用是否还持有 `Templates` 无关。
        #[tokio::test]
        async fn shutdown_ends_the_watch_thread_while_the_handle_is_held() {
            let dir = tempfile::tempdir().expect("temporary directory");
            let mut running = harness(dir.path())
                .plugin(TemplatesPlugin::new())
                .boot()
                .await
                .expect("boot");
            let templates = running.require_state::<Templates>().expect("templates");
            assert!(!finished(&templates), "the thread runs after start");
            tokio::time::timeout(EVENT_LIMIT, running.shutdown())
                .await
                .expect("shutdown within EVENT_LIMIT")
                .expect("shutdown");
            assert!(finished(&templates));
        }

        /// 后续 plugin 启动失败时，回滚同样结束线程。
        #[tokio::test]
        async fn a_rollback_ends_the_watch_thread() {
            let dir = tempfile::tempdir().expect("temporary directory");
            let kept = Kept::default();
            let boot = harness(dir.path())
                .plugin(Keeper(kept.clone()))
                .plugin(TemplatesPlugin::new())
                .boot();
            let error = tokio::time::timeout(EVENT_LIMIT, boot)
                .await
                .expect("rollback within EVENT_LIMIT")
                .err()
                .expect("the keeper fails start");
            assert!(
                error.to_string().contains("keeper startup failed"),
                "{error}"
            );
            let templates = kept.lock().unwrap().clone().expect("kept templates");
            assert!(finished(&templates));
        }
    }

    #[test]
    fn autoreload_passes_the_type_check_only_with_the_feature() {
        let root = tempfile::tempdir().expect("temporary directory");
        let checked = check(root.path(), true);
        if cfg!(feature = "templates-autoreload") {
            checked.expect("the feature is compiled in");
        } else {
            assert_eq!(
                checked.expect_err("the feature is missing"),
                AUTORELOAD_FEATURE
            );
        }
    }
}
