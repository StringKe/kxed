use axum::http::header::CONTENT_TYPE;
use axum::http::HeaderValue;
use axum::response::{IntoResponse, Response};
use kxed_core::AppErr;
use minijinja::value::Serde;
use minijinja::{path_loader, AutoEscape, Environment};
use serde::Serialize;
use std::path::Path;
use std::sync::Arc;
#[cfg(feature = "templates-autoreload")]
use std::sync::{Mutex, PoisonError};

pub(crate) type EnvSetup = Arc<dyn Fn(&mut Environment<'static>) + Send + Sync>;

/// `TemplatesPlugin` 在 start 时提供的模板句柄，按 `Arc<Templates>` 放在 `AppState`。
pub struct Templates {
    source: Source,
}

enum Source {
    Fixed(Environment<'static>),
    /// reloader 在渲染期间持有锁，同一时刻只渲染一个模板，只用于开发态。
    #[cfg(feature = "templates-autoreload")]
    Reloading {
        env: Mutex<(u64, Environment<'static>)>,
        watch: Arc<crate::templates::fingerprint::Watch>,
        dir: std::path::PathBuf,
        setup: Option<EnvSetup>,
    },
}

impl Templates {
    pub(crate) fn fixed(dir: &Path, setup: Option<&EnvSetup>) -> Self {
        Self {
            source: Source::Fixed(environment(dir, setup)),
        }
    }

    /// 在这里先建一次，start 返回时 `with_env` 已执行过一次。指纹在建 `Environment` 之前取，之后后台线程看到的改动都会让下一次渲染重建；渲染时只比较两个数，不遍历目录。
    #[cfg(feature = "templates-autoreload")]
    pub(crate) fn reloading(
        dir: std::path::PathBuf,
        setup: Option<EnvSetup>,
    ) -> Result<Self, String> {
        let watch = crate::templates::fingerprint::Watch::start(dir.clone())
            .map_err(|error| format!("starting the directory watch thread: {error}"))?;
        let built = watch.current();
        let env = Mutex::new((built, environment(&dir, setup.as_ref())));
        Ok(Self {
            source: Source::Reloading {
                env,
                watch,
                dir,
                setup,
            },
        })
    }

    #[cfg(feature = "templates-autoreload")]
    pub(crate) fn watch(&self) -> Option<&Arc<crate::templates::fingerprint::Watch>> {
        match &self.source {
            Source::Fixed(_) => None,
            Source::Reloading { watch, .. } => Some(watch),
        }
    }

    /// 模板缺失、语法或渲染错误都是 [`AppErr::wiring`] 的 500，响应体固定为 `internal error`，模板名与错误细节只写日志。
    #[track_caller]
    pub fn render<S: Serialize>(&self, name: &str, context: S) -> Result<Rendered, AppErr> {
        match self.render_body(name, context) {
            Ok(body) => Ok(Rendered {
                body,
                format: Format::of(name),
            }),
            Err(error) => Err(AppErr::wiring(format_args!("template {name:?}: {error:#}"))),
        }
    }

    pub(crate) fn render_body<S: Serialize>(
        &self,
        name: &str,
        context: S,
    ) -> Result<String, minijinja::Error> {
        match &self.source {
            Source::Fixed(env) => render_in(env, name, context),
            #[cfg(feature = "templates-autoreload")]
            Source::Reloading {
                env,
                watch,
                dir,
                setup,
            } => {
                let mut held = env.lock().unwrap_or_else(PoisonError::into_inner);
                let current = watch.current();
                if held.0 != current {
                    *held = (current, environment(dir, setup.as_ref()));
                }
                render_in(&held.1, name, context)
            }
        }
    }
}

/// 一次渲染的结果；作为响应返回时 `Content-Type` 与转义方式取自同一个按模板名的判定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    body: String,
    format: Format,
}

impl Rendered {
    pub fn body(&self) -> &str {
        &self.body
    }

    pub fn into_body(self) -> String {
        self.body
    }

    /// `.html`、`.htm` 是 `text/html`，`.xml` 是 `application/xml`，其余是 `text/plain`，都带 `charset=utf-8`。
    pub fn content_type(&self) -> &'static str {
        self.format.content_type()
    }
}

impl IntoResponse for Rendered {
    fn into_response(self) -> Response {
        let content_type = HeaderValue::from_static(self.content_type());
        ([(CONTENT_TYPE, content_type)], self.body).into_response()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Html,
    Xml,
    Text,
}

impl Format {
    /// 与 MiniJinja 默认回调相同：先去掉 `.j2`、`.jinja`、`.jinja2` 后缀再取扩展名，另外不区分大小写。
    fn of(name: &str) -> Self {
        let name = [".j2", ".jinja", ".jinja2"]
            .iter()
            .find_map(|suffix| strip_suffix_ignore_case(name, suffix))
            .unwrap_or(name);
        match name
            .rsplit('.')
            .next()
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("html" | "htm") => Self::Html,
            Some("xml") => Self::Xml,
            _ => Self::Text,
        }
    }

    fn auto_escape(self) -> AutoEscape {
        match self {
            Self::Html | Self::Xml => AutoEscape::Html,
            Self::Text => AutoEscape::None,
        }
    }

    fn content_type(self) -> &'static str {
        match self {
            Self::Html => "text/html; charset=utf-8",
            Self::Xml => "application/xml; charset=utf-8",
            Self::Text => "text/plain; charset=utf-8",
        }
    }
}

fn strip_suffix_ignore_case<'a>(name: &'a str, suffix: &str) -> Option<&'a str> {
    let split = name.len().checked_sub(suffix.len())?;
    let tail = name.get(split..)?;
    name.get(..split)
        .filter(|_| tail.eq_ignore_ascii_case(suffix))
}

fn render_in<S: Serialize>(
    env: &Environment<'static>,
    name: &str,
    context: S,
) -> Result<String, minijinja::Error> {
    env.get_template(name)?.render(Serde(context))
}

/// `path_loader` 拒绝以 `.` 开头的路径段，模板名不能跳出 `dir`。
/// 转义回调在 `setup` 之后设置，`with_env` 改不掉它，转义与响应的 `Content-Type` 始终一致。
fn environment(dir: &Path, setup: Option<&EnvSetup>) -> Environment<'static> {
    let mut env = Environment::new();
    env.set_loader(path_loader(dir));
    crate::templates::head::install(&mut env);
    if let Some(setup) = setup {
        setup(&mut env);
    }
    env.set_auto_reload(false);
    env.set_auto_escape_callback(|name| Format::of(name).auto_escape());
    env
}
