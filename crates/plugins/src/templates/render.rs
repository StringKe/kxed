use crate::templates::embedded::{EmbeddedTemplates, has_dot_segment, normalize_name};
use crate::templates::rendered::{Format, Rendered};
use crate::templates::request_ctx::{ContextExtender, current_request_data};
use crate::templates::sites::SiteTemplateEntry;
#[cfg(feature = "templates-autoreload")]
use crate::templates::sites::{BaseOrigin, reload_if_changed};
use kxed_core::AppErr;
use minijinja::value::Serde;
use minijinja::{Environment, ErrorKind, path_loader};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
#[cfg(feature = "templates-autoreload")]
use std::sync::Mutex;

pub(crate) type EnvSetup = Arc<dyn Fn(&mut Environment<'static>) + Send + Sync>;

/// `TemplatesPlugin` 在 start 时提供的模板句柄，按 `Arc<Templates>` 放在 `AppState`。
pub struct Templates {
    source: Source,
    sites: BTreeMap<String, SiteTemplateEntry>,
    context_extenders: Arc<[ContextExtender]>,
}

pub(crate) enum Source {
    Fixed(Environment<'static>),
    /// reloader 在渲染期间持有锁，同一时刻只渲染一个模板，只用于开发态。
    #[cfg(feature = "templates-autoreload")]
    Reloading {
        env: Mutex<((u64, u64), Environment<'static>)>,
        watch: Arc<crate::templates::fingerprint::Watch>,
        base_watch: Option<Arc<crate::templates::fingerprint::Watch>>,
        dir: std::path::PathBuf,
        fallback: Option<BaseOrigin>,
        setup: Option<EnvSetup>,
    },
}

impl Source {
    #[cfg(feature = "templates-autoreload")]
    pub(crate) fn watch(&self) -> Option<&Arc<crate::templates::fingerprint::Watch>> {
        match self {
            Source::Fixed(_) => None,
            Source::Reloading { watch, .. } => Some(watch),
        }
    }

    fn with_env(
        &self,
        f: impl FnOnce(&Environment<'static>) -> Result<String, minijinja::Error>,
    ) -> Result<String, minijinja::Error> {
        match self {
            Source::Fixed(env) => f(env),
            #[cfg(feature = "templates-autoreload")]
            Source::Reloading {
                env,
                watch,
                base_watch,
                dir,
                fallback,
                setup,
            } => reload_if_changed(
                env,
                watch,
                base_watch.as_ref(),
                dir,
                fallback.as_ref(),
                setup.as_ref(),
                f,
            ),
        }
    }
}

impl Templates {
    pub(crate) fn fixed(dir: &Path, setup: Option<&EnvSetup>) -> Self {
        Self {
            source: Source::Fixed(environment(dir, setup)),
            sites: BTreeMap::new(),
            context_extenders: Arc::from([]),
        }
    }

    pub(crate) fn embedded(embedded: &EmbeddedTemplates, setup: Option<&EnvSetup>) -> Self {
        Self {
            source: Source::Fixed(embedded_environment(embedded, setup)),
            sites: BTreeMap::new(),
            context_extenders: Arc::from([]),
        }
    }

    pub(crate) fn with_context_extenders(mut self, extenders: Vec<ContextExtender>) -> Self {
        self.context_extenders = extenders.into();
        self
    }

    pub(crate) fn with_sites(mut self, sites: BTreeMap<String, SiteTemplateEntry>) -> Self {
        self.sites = sites;
        self
    }

    pub(crate) fn context_extenders(&self) -> &[ContextExtender] {
        &self.context_extenders
    }

    pub(crate) fn site_error_pages(&self, namespace: &str) -> Option<&str> {
        self.sites
            .get(namespace)
            .and_then(|site| site.error_pages.as_deref())
    }

    /// 在这里先建一次，start 返回时 `with_env` 已执行过一次。指纹在建 `Environment` 之前取，之后后台线程看到的改动都会让下一次渲染重建；渲染时只比较两个数，不遍历目录。
    #[cfg(feature = "templates-autoreload")]
    pub(crate) fn reloading(
        dir: std::path::PathBuf,
        setup: Option<EnvSetup>,
    ) -> Result<Self, String> {
        let watch = crate::templates::fingerprint::Watch::start(dir.clone())
            .map_err(|error| format!("starting the directory watch thread: {error}"))?;
        let built = (watch.current(), 0);
        let env = Mutex::new((built, environment(&dir, setup.as_ref())));
        Ok(Self {
            source: Source::Reloading {
                env,
                watch,
                base_watch: None,
                dir,
                fallback: None,
                setup,
            },
            sites: BTreeMap::new(),
            context_extenders: Arc::from([]),
        })
    }

    #[cfg(feature = "templates-autoreload")]
    pub(crate) fn watch(&self) -> Option<&Arc<crate::templates::fingerprint::Watch>> {
        self.source.watch()
    }

    #[cfg(feature = "templates-autoreload")]
    pub(crate) fn all_watches(&self) -> Vec<Arc<crate::templates::fingerprint::Watch>> {
        let mut watches = Vec::new();
        if let Some(watch) = self.source.watch() {
            watches.push(Arc::clone(watch));
        }
        for site in self.sites.values() {
            if let Some(watch) = site.watch() {
                watches.push(Arc::clone(watch));
            }
        }
        watches
    }

    /// 模板缺失、语法或渲染错误都是 [`AppErr::wiring`] 的 500，响应体固定为 `internal error`，模板名与错误细节只写日志。
    /// 在 HTTP 请求作用域内自动感知当前请求的 `SitePolicy.template.namespace`。
    #[track_caller]
    pub fn render<S: Serialize>(&self, name: &str, context: S) -> Result<Rendered, AppErr> {
        let namespace = current_request_data().and_then(|data| data.template_namespace.clone());
        self.render_for_site(namespace.as_deref(), name, context)
    }

    /// 按显式站点命名空间渲染模板；`namespace` 为 `None` 或未注册时使用基础模板环境。
    #[track_caller]
    pub fn render_for_site<S: Serialize>(
        &self,
        namespace: Option<&str>,
        name: &str,
        context: S,
    ) -> Result<Rendered, AppErr> {
        let result = trace_render("render", name, namespace, || {
            self.render_body_for_site(namespace, name, context)
        });
        match result {
            Ok(body) => Ok(Rendered {
                body,
                format: Format::of(name),
            }),
            Err(error) => Err(AppErr::wiring(format_args!("template {name:?}: {error:#}"))),
        }
    }

    /// 仅渲染指定 `{% block ... %}` 片段（适合 HTMX / Turbo 局部刷新），保留自动转义与 `Content-Type`；块缺失返回 500 `AppErr::wiring`。
    #[track_caller]
    pub fn render_block<S: Serialize>(
        &self,
        name: &str,
        block: &str,
        context: S,
    ) -> Result<Rendered, AppErr> {
        let namespace = current_request_data().and_then(|data| data.template_namespace.clone());
        self.render_block_for_site(namespace.as_deref(), name, block, context)
    }

    /// 按显式站点命名空间仅渲染指定 `{% block ... %}` 片段。
    #[track_caller]
    pub fn render_block_for_site<S: Serialize>(
        &self,
        namespace: Option<&str>,
        name: &str,
        block: &str,
        context: S,
    ) -> Result<Rendered, AppErr> {
        let result = trace_render("render_block", name, namespace, || {
            self.render_block_body_for_site(namespace, name, block, context)
        });
        match result {
            Ok(body) => Ok(Rendered {
                body,
                format: Format::of(name),
            }),
            Err(error) => Err(AppErr::wiring(format_args!(
                "template {name:?} block {block:?}: {error:#}"
            ))),
        }
    }

    pub(crate) fn render_body_base<S: Serialize>(
        &self,
        name: &str,
        context: S,
    ) -> Result<String, minijinja::Error> {
        self.source.with_env(|env| render_in(env, name, context))
    }

    pub(crate) fn render_body_for_site<S: Serialize>(
        &self,
        namespace: Option<&str>,
        name: &str,
        context: S,
    ) -> Result<String, minijinja::Error> {
        self.resolve_source(namespace, name)?
            .with_env(|env| render_in(env, name, context))
    }

    fn render_block_body_for_site<S: Serialize>(
        &self,
        namespace: Option<&str>,
        name: &str,
        block: &str,
        context: S,
    ) -> Result<String, minijinja::Error> {
        self.resolve_source(namespace, name)?
            .with_env(|env| render_block_in(env, name, block, context))
    }

    fn resolve_source(
        &self,
        namespace: Option<&str>,
        name: &str,
    ) -> Result<&Source, minijinja::Error> {
        let Some(ns) = namespace else {
            return Ok(&self.source);
        };
        let Some(site) = self.sites.get(ns) else {
            return Ok(&self.source);
        };
        if let Some(source) = &site.source {
            return Ok(source);
        }
        if site.fallback_to_default {
            return Ok(&self.source);
        }
        Err(minijinja::Error::new(
            ErrorKind::TemplateNotFound,
            format!("template {name:?} not found in site {ns:?}"),
        ))
    }
}

fn trace_render(
    op: &'static str,
    name: &str,
    namespace: Option<&str>,
    run: impl FnOnce() -> Result<String, minijinja::Error>,
) -> Result<String, minijinja::Error> {
    let started = kxed_core::debug_trace::is_recording().then(std::time::Instant::now);
    let result = run();
    if let Some(started) = started {
        let (bytes, ok) = match &result {
            Ok(body) => (body.len(), true),
            Err(_) => (0, false),
        };
        crate::templates::trace::record_render(op, name, namespace, bytes, ok, started);
    }
    result
}

fn render_in<S: Serialize>(
    env: &Environment<'static>,
    name: &str,
    context: S,
) -> Result<String, minijinja::Error> {
    env.get_template(name)?.render(Serde(context))
}

fn render_block_in<S: Serialize>(
    env: &Environment<'static>,
    name: &str,
    block: &str,
    context: S,
) -> Result<String, minijinja::Error> {
    let template = env.get_template(name)?;
    let mut captured = template.render_captured_to(Serde(context), std::io::sink())?;
    captured.with_state_mut(|state| state.render_block(block))
}

/// `path_loader` 拒绝以 `.` 开头的路径段，模板名不能跳出 `dir`。
/// 转义回调在 `setup` 之后设置，`with_env` 改不掉它，转义与响应的 `Content-Type` 始终一致。
fn environment(dir: &Path, setup: Option<&EnvSetup>) -> Environment<'static> {
    let mut env = Environment::new();
    env.set_loader(path_loader(dir));
    configure_environment(&mut env, setup);
    env
}

fn embedded_environment(
    embedded: &EmbeddedTemplates,
    setup: Option<&EnvSetup>,
) -> Environment<'static> {
    let entries = embedded.shared_entries();
    let mut env = Environment::new();
    env.set_loader(move |name| {
        let normalized = normalize_name(name);
        if has_dot_segment(&normalized) {
            return Ok(None);
        }
        Ok(entries.get(&normalized).cloned())
    });
    configure_environment(&mut env, setup);
    env
}

pub(crate) fn configure_environment(env: &mut Environment<'static>, setup: Option<&EnvSetup>) {
    crate::templates::head::install(env);
    crate::templates::builtins::install(env);
    if let Some(setup) = setup {
        setup(env);
    }
    env.set_auto_reload(false);
    env.set_auto_escape_callback(|name| Format::of(name).auto_escape());
}
