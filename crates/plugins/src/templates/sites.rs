use crate::templates::embedded::{has_dot_segment, normalize_name, EmbeddedTemplates};
use crate::templates::render::{configure_environment, EnvSetup, Source};
use crate::templates::TemplatesConfig;
use kxed_core::plugin::{PluginError, PluginResult};
use minijinja::{path_loader, Environment};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
#[cfg(feature = "templates-autoreload")]
use std::sync::Arc;
#[cfg(feature = "templates-autoreload")]
use std::sync::{Mutex, PoisonError};

/// 代码级站点模板覆盖（由 `TemplatesPlugin::with_site_*` 收集，启动时与 `[templates.sites.<ns>]` 合并）。
#[derive(Default)]
pub(crate) struct SiteTemplateOverride {
    pub(crate) dir: Option<PathBuf>,
    pub(crate) embedded: Option<EmbeddedTemplates>,
    pub(crate) fallback_to_default: Option<bool>,
}

/// 基础模板源的只读描述，供开启 `fallback_to_default` 的站点模板在 `extends`/`include` 时回退基础源。
#[derive(Clone)]
pub(crate) enum BaseOrigin {
    Dir(PathBuf),
    Embedded(EmbeddedTemplates),
}

/// 单个站点命名空间的运行期模板配置与环境。
pub(crate) struct SiteTemplateEntry {
    pub(crate) source: Option<Source>,
    pub(crate) error_pages: Option<String>,
    pub(crate) fallback_to_default: bool,
}

impl SiteTemplateEntry {
    #[cfg(feature = "templates-autoreload")]
    pub(crate) fn watch(&self) -> Option<&Arc<crate::templates::fingerprint::Watch>> {
        self.source.as_ref().and_then(Source::watch)
    }
}

/// 校验配置与代码覆盖中声明的所有站点磁盘目录存在。
pub(crate) fn check_site_dirs(
    config: &TemplatesConfig,
    overrides: &BTreeMap<String, SiteTemplateOverride>,
) -> PluginResult {
    for namespace in merged_namespaces(config, overrides) {
        let cfg = config.sites.get(&namespace);
        let ovr = overrides.get(&namespace);
        if ovr.and_then(|o| o.embedded.as_ref()).is_some() {
            continue;
        }
        let dir = ovr
            .and_then(|o| o.dir.as_ref())
            .or_else(|| cfg.and_then(|c| c.dir.as_ref()));
        if let Some(dir) = dir {
            canonical_site_dir(&namespace, dir)?;
        }
    }
    Ok(())
}

/// 构建全部站点的运行期模板环境表（共享基础 `setup` 回调与 `builtins`）。
pub(crate) fn build_site_entries(
    config: &TemplatesConfig,
    overrides: &BTreeMap<String, SiteTemplateOverride>,
    base_origin: &BaseOrigin,
    #[cfg(feature = "templates-autoreload")] base_watch: Option<
        Arc<crate::templates::fingerprint::Watch>,
    >,
    setup: Option<&EnvSetup>,
) -> PluginResult<BTreeMap<String, SiteTemplateEntry>> {
    let mut entries = BTreeMap::new();
    for namespace in merged_namespaces(config, overrides) {
        let cfg = config.sites.get(&namespace);
        let ovr = overrides.get(&namespace);
        let fallback_to_default = ovr
            .and_then(|o| o.fallback_to_default)
            .or_else(|| cfg.map(|c| c.fallback_to_default))
            .unwrap_or(true);
        let error_pages = cfg
            .and_then(|c| c.error_pages.as_deref())
            .map(|dir| dir.trim().trim_matches('/').to_owned());
        let dir_opt = ovr
            .and_then(|o| o.dir.as_ref())
            .or_else(|| cfg.and_then(|c| c.dir.as_ref()));
        let embedded_opt = ovr.and_then(|o| o.embedded.as_ref());
        let fallback = fallback_to_default.then(|| base_origin.clone());

        let source = match (embedded_opt, dir_opt, config.autoreload) {
            (Some(embedded), _, false) => Some(Source::Fixed(site_embedded_env(
                embedded,
                fallback.as_ref(),
                setup,
            ))),
            (Some(embedded), Some(dir), true) => match canonical_site_dir(&namespace, dir) {
                Ok(canonical) => Some(build_reloading_site(
                    canonical,
                    fallback,
                    #[cfg(feature = "templates-autoreload")]
                    base_watch.clone(),
                    setup.cloned(),
                )?),
                Err(_) => Some(Source::Fixed(site_embedded_env(
                    embedded,
                    fallback.as_ref(),
                    setup,
                ))),
            },
            (Some(embedded), None, true) => Some(Source::Fixed(site_embedded_env(
                embedded,
                fallback.as_ref(),
                setup,
            ))),
            (None, Some(dir), true) => Some(build_reloading_site(
                canonical_site_dir(&namespace, dir)?,
                fallback,
                #[cfg(feature = "templates-autoreload")]
                base_watch.clone(),
                setup.cloned(),
            )?),
            (None, Some(dir), false) => {
                let canonical = canonical_site_dir(&namespace, dir)?;
                Some(Source::Fixed(site_dir_env(
                    &canonical,
                    fallback.as_ref(),
                    setup,
                )))
            }
            (None, None, _) => None,
        };
        entries.insert(
            namespace,
            SiteTemplateEntry {
                source,
                error_pages,
                fallback_to_default,
            },
        );
    }
    Ok(entries)
}

fn merged_namespaces(
    config: &TemplatesConfig,
    overrides: &BTreeMap<String, SiteTemplateOverride>,
) -> BTreeSet<String> {
    config
        .sites
        .keys()
        .chain(overrides.keys())
        .cloned()
        .collect()
}

fn canonical_site_dir(namespace: &str, dir: &Path) -> PluginResult<PathBuf> {
    std::fs::canonicalize(dir)
        .ok()
        .filter(|path| path.is_dir())
        .ok_or_else(|| {
            PluginError::message(format!(
                "templates: templates.sites.{namespace}.dir {} is not an existing directory",
                dir.display()
            ))
        })
}

pub(crate) fn site_dir_env(
    dir: &Path,
    fallback: Option<&BaseOrigin>,
    setup: Option<&EnvSetup>,
) -> Environment<'static> {
    let primary = path_loader(dir);
    let mut env = Environment::new();
    match fallback {
        None => env.set_loader(primary),
        Some(BaseOrigin::Dir(base_dir)) => {
            let secondary = path_loader(base_dir);
            env.set_loader(move |name| match primary(name)? {
                Some(src) => Ok(Some(src)),
                None => secondary(name),
            });
        }
        Some(BaseOrigin::Embedded(base_embedded)) => {
            let base_entries = base_embedded.shared_entries();
            env.set_loader(move |name| match primary(name)? {
                Some(src) => Ok(Some(src)),
                None => Ok(lookup_embedded(&base_entries, name)?.map(Into::into)),
            });
        }
    }
    configure_environment(&mut env, setup);
    env
}

fn site_embedded_env(
    embedded: &EmbeddedTemplates,
    fallback: Option<&BaseOrigin>,
    setup: Option<&EnvSetup>,
) -> Environment<'static> {
    let primary_entries = embedded.shared_entries();
    let mut env = Environment::new();
    match fallback {
        None => env.set_loader(move |name| lookup_embedded(&primary_entries, name)),
        Some(BaseOrigin::Dir(base_dir)) => {
            let secondary = path_loader(base_dir);
            env.set_loader(move |name| match lookup_embedded(&primary_entries, name)? {
                Some(src) => Ok(Some(src.into())),
                None => secondary(name),
            });
        }
        Some(BaseOrigin::Embedded(base_embedded)) => {
            let base_entries = base_embedded.shared_entries();
            env.set_loader(move |name| match lookup_embedded(&primary_entries, name)? {
                Some(src) => Ok(Some(src)),
                None => lookup_embedded(&base_entries, name),
            });
        }
    }
    configure_environment(&mut env, setup);
    env
}

fn lookup_embedded(
    entries: &BTreeMap<String, String>,
    name: &str,
) -> Result<Option<String>, minijinja::Error> {
    let normalized = normalize_name(name);
    if has_dot_segment(&normalized) {
        return Ok(None);
    }
    Ok(entries.get(&normalized).cloned())
}

#[cfg(feature = "templates-autoreload")]
fn build_reloading_site(
    dir: PathBuf,
    fallback: Option<BaseOrigin>,
    base_watch: Option<Arc<crate::templates::fingerprint::Watch>>,
    setup: Option<EnvSetup>,
) -> PluginResult<Source> {
    let watch = crate::templates::fingerprint::Watch::start(dir.clone()).map_err(|error| {
        PluginError::message(format!(
            "templates: autoreload site directory watch thread: {error}"
        ))
    })?;
    let built = (
        watch.current(),
        base_watch.as_ref().map_or(0, |w| w.current()),
    );
    let env = Mutex::new((built, site_dir_env(&dir, fallback.as_ref(), setup.as_ref())));
    Ok(Source::Reloading {
        env,
        watch,
        base_watch,
        dir,
        fallback,
        setup,
    })
}

#[cfg(not(feature = "templates-autoreload"))]
fn build_reloading_site(
    _dir: PathBuf,
    _fallback: Option<BaseOrigin>,
    _setup: Option<EnvSetup>,
) -> PluginResult<Source> {
    Err(PluginError::message(
        "templates: templates.autoreload = true needs the kxed feature `templates-autoreload` (kxed-plugins feature `templates-autoreload`)",
    ))
}

#[cfg(feature = "templates-autoreload")]
pub(crate) fn reload_if_changed(
    env: &Mutex<((u64, u64), Environment<'static>)>,
    watch: &crate::templates::fingerprint::Watch,
    base_watch: Option<&Arc<crate::templates::fingerprint::Watch>>,
    dir: &Path,
    fallback: Option<&BaseOrigin>,
    setup: Option<&EnvSetup>,
    f: impl FnOnce(&Environment<'static>) -> Result<String, minijinja::Error>,
) -> Result<String, minijinja::Error> {
    let mut held = env.lock().unwrap_or_else(PoisonError::into_inner);
    let current = (watch.current(), base_watch.map_or(0, |w| w.current()));
    if held.0 != current {
        *held = (current, site_dir_env(dir, fallback, setup));
    }
    f(&held.1)
}
