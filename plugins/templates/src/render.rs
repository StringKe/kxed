use axum::http::header::CONTENT_TYPE;
use axum::http::HeaderValue;
use axum::response::{IntoResponse, Response};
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
    Reloading {
        reloader: minijinja_autoreload::AutoReloader,
        watch: Arc<crate::fingerprint::Watch>,
    },
}

impl Templates {
    pub(crate) fn fixed(dir: &Path, setup: Option<&EnvSetup>) -> Self {
        Self {
            source: Source::Fixed(environment(dir, setup)),
        }
    }

    /// 在这里先建一次，start 返回时 `with_env` 已执行过一次。指纹在建 `Environment` 之前取，
    /// 之后后台线程看到的改动都会让下一次渲染重建；渲染时只比较两个数，不遍历目录。
    #[cfg(feature = "autoreload")]
    pub(crate) fn reloading(
        dir: std::path::PathBuf,
        setup: Option<EnvSetup>,
    ) -> Result<Self, String> {
        let watch = crate::fingerprint::Watch::start(dir.clone())
            .map_err(|error| format!("starting the directory watch thread: {error}"))?;
        let held = watch.clone();
        let reloader = minijinja_autoreload::AutoReloader::new(move |notifier| {
            let built = watch.current();
            let checker = watch.clone();
            notifier.set_callback(move || checker.current() != built);
            Ok(environment(&dir, setup.as_ref()))
        });
        if let Err(error) = reloader.acquire_env().map(drop) {
            held.stop();
            return Err(format!("{error:#}"));
        }
        Ok(Self {
            source: Source::Reloading {
                reloader,
                watch: held,
            },
        })
    }

    #[cfg(feature = "autoreload")]
    pub(crate) fn watch(&self) -> Option<&Arc<crate::fingerprint::Watch>> {
        match &self.source {
            Source::Fixed(_) => None,
            Source::Reloading { watch, .. } => Some(watch),
        }
    }

    /// 模板缺失、语法或渲染错误都返回 500，响应体固定为 `internal error`，模板名与错误细节只写日志。
    #[track_caller]
    pub fn render<S: Serialize>(&self, name: &str, context: S) -> Result<Rendered, AppErr> {
        let rendered = match &self.source {
            Source::Fixed(env) => render_in(env, name, context),
            #[cfg(feature = "autoreload")]
            Source::Reloading { reloader, .. } => reloader
                .acquire_env()
                .and_then(|env| render_in(&env, name, context)),
        };
        match rendered {
            Ok(body) => Ok(Rendered {
                body,
                format: Format::of(name),
            }),
            Err(error) => Err(AppErr::internal(format_args!(
                "template {name:?}: {error:#}"
            ))),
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
    env.get_template(name)?.render(context)
}

/// `path_loader` 拒绝以 `.` 开头的路径段，模板名不能跳出 `dir`。
/// 转义回调在 `setup` 之后设置，`with_env` 改不掉它，转义与响应的 `Content-Type` 始终一致。
fn environment(dir: &Path, setup: Option<&EnvSetup>) -> Environment<'static> {
    let mut env = Environment::new();
    env.set_loader(path_loader(dir));
    if let Some(setup) = setup {
        setup(&mut env);
    }
    env.set_auto_escape_callback(|name| Format::of(name).auto_escape());
    env
}

/// 从任何带 `AppCtx` 的上下文渲染模板；没有安装 `TemplatesPlugin` 时返回 500，code `state_not_registered`。
pub trait AppCtxTemplates {
    fn render_template<S: Serialize>(&self, name: &str, context: S) -> Result<Rendered, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxTemplates for C {
    #[track_caller]
    fn render_template<S: Serialize>(&self, name: &str, context: S) -> Result<Rendered, AppErr> {
        self.as_ref()
            .require_state::<Templates>()?
            .render(name, context)
    }
}
