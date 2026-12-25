mod engine;
mod page;
mod random;
#[cfg(test)]
mod tests;
mod tree;

pub use page::NshPage;

use kxed_core::AppErr;
use kxed_core::http::extract::Request;
use kxed_core::http::response::{Html, IntoResponse, Response};
use kxed_core::http::{StatusCode, header};
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use url::Url;

type Load =
    dyn Fn(Request) -> Pin<Box<dyn Future<Output = Result<NshPage, AppErr>> + Send>> + Send + Sync;

/// 将同一次构建的 QuickJS 源码和 Web 资源用于按请求渲染。
#[derive(Clone)]
pub struct NshSsr {
    web: PathBuf,
    base: Url,
    template: Arc<page::Template>,
    source: Arc<str>,
    load: Arc<Load>,
    permits: Arc<Semaphore>,
    budget: Duration,
    capabilities: Arc<str>,
    unrendered: Arc<[String]>,
}

/// 服务端应用只拿到写 Head 的宿主通道。
const CAPABILITIES: &str = r#"{"host":["kx:head"]}"#;

impl NshSsr {
    /// `dir` 是双端构建的输出目录，`origin` 是站点公开源。加载器只处理页面请求，负责鉴权和首屏数据。
    pub fn load<F, Fut>(dir: impl AsRef<Path>, origin: &str, loader: F) -> io::Result<Self>
    where
        F: Fn(Request) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<NshPage, AppErr>> + Send + 'static,
    {
        let base = Url::parse(origin).map_err(io::Error::other)?;
        if !matches!(base.scheme(), "http" | "https")
            || !base.username().is_empty()
            || base.password().is_some()
            || base.path() != "/"
            || base.query().is_some()
            || base.fragment().is_some()
        {
            return Err(io::Error::other(
                "nsh SSR 需要不含路径和凭证的 HTTP(S) 站点源",
            ));
        }
        let web = dir.as_ref().join("web");
        let server = dir.as_ref().join("server");
        let id = std::fs::read_to_string(server.join("build-id"))?;
        let source = std::fs::read_to_string(server.join("bundle.js"))?;
        if source.trim().is_empty() {
            return Err(io::Error::other("nsh SSR 服务端应用为空"));
        }
        let template = page::Template::parse(
            std::fs::read_to_string(web.join("index.html"))?,
            id.trim(),
            &source,
        )?;
        Ok(Self {
            web,
            base,
            source: source.into(),
            template: Arc::new(template),
            load: Arc::new(move |req| Box::pin(loader(req))),
            permits: Arc::new(Semaphore::new(4)),
            budget: Duration::from_secs(2),
            capabilities: CAPABILITIES.into(),
            unrendered: Arc::new([]),
        })
    }

    /// 不在服务端渲染的路由，例如个人页和登录页：`/me` 匹配 `/me` 与 `/me/...`，不匹配 `/members`。
    /// 命中的请求直接返回未渲染的 `index.html`，不占渲染名额，也不运行加载器，加载器里的鉴权因此不作用于这些路由。
    pub fn with_unrendered_routes<I>(mut self, routes: I) -> io::Result<Self>
    where
        I: IntoIterator,
        I::Item: Into<String>,
    {
        let routes = routes
            .into_iter()
            .map(Into::into)
            .map(|route| {
                let trimmed = route.trim_end_matches('/');
                // 根路径按段前缀会命中全部页面，等于关掉直出；要关掉直出改用 `with_web_dir`。
                let valid = route.starts_with('/')
                    && !trimmed.is_empty()
                    && !route.contains(['?', '#', '*', '\\'])
                    && !route.split('/').any(|seg| seg == "." || seg == "..");
                valid.then(|| trimmed.to_owned()).ok_or_else(|| {
                    io::Error::other(format!("nsh SSR 路由须是以 / 开头的非根路径：{route}"))
                })
            })
            .collect::<io::Result<Vec<_>>>()?;
        self.unrendered = routes.into();
        Ok(self)
    }

    pub(super) fn renders(&self, path: &str) -> bool {
        !self.unrendered.iter().any(|route| {
            path.strip_prefix(route.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    }

    /// 首屏 `<img>` 可引用的远程主机：`cdn.example.com`、`*.example.com`（其子域）或 `*`（任意主机）。
    /// 只决定直出 HTML 里的图片地址：服务端没有 HTTP 栈，`fetch` 和套接字照旧发不出去。
    pub fn with_network_hosts<I>(mut self, hosts: I) -> io::Result<Self>
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        let hosts = hosts
            .into_iter()
            .map(|host| {
                nsh_core::access::HostPattern::new(host.as_ref())
                    .map(|_| host.as_ref().trim().to_owned())
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(io::Error::other)?;
        let capabilities = serde_json::json!({"host": ["kx:head"], "network": {"hosts": hosts}});
        self.capabilities = capabilities.to_string().into();
        Ok(self)
    }

    /// 并发数限制同时处理的页面请求数（含 loader），单次预算覆盖 loader、阻塞队列、引擎启动和渲染。
    pub fn with_limits(mut self, parallelism: usize, budget: Duration) -> io::Result<Self> {
        if !(1..=Semaphore::MAX_PERMITS).contains(&parallelism)
            || budget.is_zero()
            || budget > Duration::from_secs(60)
        {
            return Err(io::Error::other(
                "nsh SSR 需要有效的并发数和 0 至 60 秒的正渲染预算",
            ));
        }
        self.permits = Arc::new(Semaphore::new(parallelism));
        self.budget = budget;
        Ok(self)
    }

    pub(super) fn web_dir(&self) -> &Path {
        &self.web
    }

    pub(super) async fn respond(&self, req: Request) -> Result<Response, AppErr> {
        let mut url = self.base.clone();
        url.set_path(req.uri().path());
        url.set_query(req.uri().query());
        // 先占渲染名额再跑 loader，同一个期限覆盖 loader 与渲染：满载时不再先查库后才 503，慢 loader 也不会拖过预算。
        let permit = self
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "nsh renderer busy"))?;
        let deadline = tokio::time::Instant::now() + self.budget;
        let page = tokio::time::timeout_at(deadline, (self.load)(req))
            .await
            .map_err(|_| timed_out())??;
        let status = page.status;
        let template = self.template.clone();
        let source = self.source.clone();
        let base = self.base.clone();
        let capabilities = self.capabilities.clone();
        let mut render = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let budget = deadline.saturating_duration_since(tokio::time::Instant::now());
            if budget.is_zero() {
                return Err("nsh 渲染超时".to_owned());
            }
            let output = engine::render(
                &source,
                &page,
                &url,
                &base,
                budget,
                &template.assets,
                &capabilities,
            )?;
            template.document(&page, output, url)
        });
        let result = tokio::time::timeout_at(deadline, &mut render).await;
        let html = match result {
            Ok(result) if tokio::time::Instant::now() < deadline => result
                .map_err(AppErr::internal)?
                .map_err(AppErr::internal)?,
            _ => {
                render.abort();
                return Err(timed_out());
            }
        };
        Ok((
            status,
            [(header::CACHE_CONTROL, "private, no-store")],
            Html(html),
        )
            .into_response())
    }
}

fn timed_out() -> AppErr {
    AppErr::new(StatusCode::GATEWAY_TIMEOUT, "nsh render timed out")
}
