use axum::response::Html;
use kxed_core::{AppCtx, AppErr};
use minijinja::{path_loader, AutoEscape, Environment};
use serde::Serialize;
use std::path::Path;
use std::sync::Arc;

pub(crate) type EnvSetup = Arc<dyn Fn(&mut Environment<'static>) + Send + Sync>;

/// `TemplatesPlugin` 在 start 时提供的模板句柄，按 `Arc<Templates>` 放在 `AppState`。
pub struct Templates {
    source: Source,
}

enum Source {
    Fixed(Environment<'static>),
    /// reloader 在渲染期间持有锁，同一时刻只渲染一个模板，只用于开发态。
    #[cfg(feature = "autoreload")]
    Reloading(minijinja_autoreload::AutoReloader),
}

impl Templates {
    pub(crate) fn fixed(dir: &Path, setup: Option<&EnvSetup>) -> Self {
        Self {
            source: Source::Fixed(environment(dir, setup)),
        }
    }

    #[cfg(feature = "autoreload")]
    pub(crate) fn reloading(dir: std::path::PathBuf, setup: Option<EnvSetup>) -> Self {
        let reloader = minijinja_autoreload::AutoReloader::new(move |notifier| {
            notifier.watch_path(&dir, true);
            Ok(environment(&dir, setup.as_ref()))
        });
        Self {
            source: Source::Reloading(reloader),
        }
    }

    /// 模板缺失、语法或渲染错误都返回 500，响应体固定为 `internal error`，模板名与错误细节只写日志。
    #[track_caller]
    pub fn render<S: Serialize>(&self, name: &str, context: S) -> Result<Html<String>, AppErr> {
        let rendered = match &self.source {
            Source::Fixed(env) => render_in(env, name, context),
            #[cfg(feature = "autoreload")]
            Source::Reloading(reloader) => reloader
                .acquire_env()
                .and_then(|env| render_in(&env, name, context)),
        };
        match rendered {
            Ok(html) => Ok(Html(html)),
            Err(error) => Err(AppErr::internal(format_args!(
                "template {name:?}: {error:#}"
            ))),
        }
    }
}

fn render_in<S: Serialize>(
    env: &Environment<'static>,
    name: &str,
    context: S,
) -> Result<String, minijinja::Error> {
    env.get_template(name)?.render(context)
}

/// `path_loader` 拒绝以 `.` 开头的路径段，模板名不能跳出 `dir`。
fn environment(dir: &Path, setup: Option<&EnvSetup>) -> Environment<'static> {
    let mut env = Environment::new();
    env.set_loader(path_loader(dir));
    env.set_auto_escape_callback(|name| match Path::new(name).extension() {
        Some(extension) if extension == "html" || extension == "xml" => AutoEscape::Html,
        _ => AutoEscape::None,
    });
    if let Some(setup) = setup {
        setup(&mut env);
    }
    env
}

/// 从任何带 `AppCtx` 的上下文渲染模板；没有安装 `TemplatesPlugin` 时返回 500。
pub trait AppCtxTemplates {
    fn render_template<S: Serialize>(&self, name: &str, context: S)
        -> Result<Html<String>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxTemplates for C {
    #[track_caller]
    fn render_template<S: Serialize>(
        &self,
        name: &str,
        context: S,
    ) -> Result<Html<String>, AppErr> {
        match self.as_ref().state::<Templates>() {
            Some(templates) => templates.render(name, context),
            None => Err(AppErr::internal("TemplatesPlugin is not installed")),
        }
    }
}
