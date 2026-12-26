#[cfg(test)]
mod tests;

use crate::http::Router;
use crate::http::middleware::Middleware;
use crate::plugin::{PluginError, PluginResult};
use parking_lot::Mutex;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum HttpStage {
    /// 套在 `Security` 外侧，让 Security、认证与授权在外层返回的 4xx 也能被改写成错误页。
    ErrorPages,
    Security,
    /// 位于 `Security` 内侧、`Session`/`Authentication` 外侧的非单例请求作用域阶段（如写后读主库 sticky、请求级上下文采集）。
    RequestScope,
    Session,
    Authentication,
    Authorization,
    ApplicationHooks,
}

impl HttpStage {
    fn is_singleton(self) -> bool {
        !matches!(self, Self::RequestScope | Self::ApplicationHooks)
    }
}

struct DeferredOverlay {
    router: Router,
    compose: Box<dyn FnOnce(Router, Router) -> Router + Send + 'static>,
}

pub struct PublicHttpGraphs {
    http: Router,
    websocket: Option<Router>,
    route_layer_http: bool,
    overlays: Vec<DeferredOverlay>,
}

impl PublicHttpGraphs {
    /// 创建 custom host 即将交给 Plugin pipeline 的 HTTP 和 WebSocket graph。
    pub fn new(http: Router, websocket: Option<Router>) -> Self {
        Self {
            http,
            websocket,
            route_layer_http: false,
            overlays: Vec::new(),
        }
    }

    pub fn layer_all<M>(self, layer: M) -> Self
    where
        M: Middleware + Clone,
    {
        let http = if self.route_layer_http {
            self.http.route_layer(layer.clone())
        } else {
            self.http.layer(layer.clone())
        };
        let overlays = self
            .overlays
            .into_iter()
            .map(|mut overlay| {
                overlay.router = overlay.router.route_layer(layer.clone());
                overlay
            })
            .collect();
        Self {
            http,
            websocket: self.websocket.map(|router| router.layer(layer)),
            route_layer_http: self.route_layer_http,
            overlays,
        }
    }

    /// 仅包裹 HTTP 主路由及待合成覆盖路由，不影响独立 WebSocket 路由。
    pub fn layer_main<M>(self, layer: M) -> Self
    where
        M: Middleware + Clone,
    {
        let http = if self.route_layer_http {
            self.http.route_layer(layer.clone())
        } else {
            self.http.layer(layer.clone())
        };
        let overlays = self
            .overlays
            .into_iter()
            .map(|mut overlay| {
                overlay.router = overlay.router.route_layer(layer.clone());
                overlay
            })
            .collect();
        Self {
            http,
            websocket: self.websocket,
            route_layer_http: self.route_layer_http,
            overlays,
        }
    }

    /// 登记延迟合成的覆盖路由（如按 Host 分发的后台路由）：在认证与授权阶段先分别套用策略，
    /// 进入 `Session` / `Security` 前再按 `compose(overlay, main)` 合成最终路由树。
    pub fn mount_overlay(
        mut self,
        overlay: Router,
        compose: impl FnOnce(Router, Router) -> Router + Send + 'static,
    ) -> Self {
        self.overlays.push(DeferredOverlay {
            router: overlay,
            compose: Box::new(compose),
        });
        self
    }

    pub fn map_main(mut self, transform: impl FnOnce(Router) -> Router) -> Self {
        // 在认证/授权阶段（`route_layer_http == true`）若有自定义插件经 `map_main` 挂载认证层，
        // 先合成延迟覆盖路由，避免按 Host 挂载的后台路由漏掉自定义认证。
        if self.route_layer_http && !self.overlays.is_empty() {
            self = self.materialize_overlays();
        }
        Self {
            http: transform(self.http),
            websocket: self.websocket,
            route_layer_http: self.route_layer_http,
            overlays: self.overlays,
        }
    }

    pub fn merge_main(self, router: Router) -> Self {
        self.map_main(|current| current.merge(router))
    }

    fn materialize_overlays(mut self) -> Self {
        for overlay in self.overlays.drain(..) {
            self.http = (overlay.compose)(overlay.router, self.http);
        }
        self
    }

    /// 取回完成 Plugin transform 的两个 Router graph。
    pub fn into_parts(self) -> (Router, Option<Router>) {
        let materialized = self.materialize_overlays();
        (materialized.http, materialized.websocket)
    }
}

type HttpTransform = Box<dyn FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static>;

struct HttpRegistration {
    owner: &'static str,
    substage: u8,
    rank: usize,
    stage: HttpStage,
    transform: HttpTransform,
}

#[derive(Default)]
struct RegistryState {
    sealed: bool,
    registrations: Vec<HttpRegistration>,
}

#[derive(Clone, Default)]
pub(crate) struct HttpPipelineRegistry {
    state: Arc<Mutex<RegistryState>>,
}

impl HttpPipelineRegistry {
    pub(crate) fn register<F>(
        &self,
        owner: &'static str,
        rank: usize,
        stage: HttpStage,
        transform: F,
    ) -> PluginResult
    where
        F: FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static,
    {
        self.register_with_substage(owner, 1, rank, stage, transform)
    }

    /// 兜底路由最先套用、位于最内层：其余 `ApplicationHooks`（如按 Host 分发后台的 Livecell）包在它外面，
    /// 未命中的请求最后才落到这里。
    pub(crate) fn register_fallback_route<F>(
        &self,
        owner: &'static str,
        rank: usize,
        transform: F,
    ) -> PluginResult
    where
        F: FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static,
    {
        self.register_with_substage(owner, 2, rank, HttpStage::ApplicationHooks, transform)
    }

    pub(crate) fn register_request_hook<F>(
        &self,
        owner: &'static str,
        rank: usize,
        transform: F,
    ) -> PluginResult
    where
        F: FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static,
    {
        self.register_with_substage(owner, 0, rank, HttpStage::ApplicationHooks, transform)
    }

    /// 宿主外层安全守卫（维护守卫与 `SitePolicyLayer`）挂在 `HttpStage::Security` 最外侧（`ErrorPages` 内侧），
    /// 不占插件级 `HttpStage::Security` 单例槽位，避免与自定义安全插件冲突。
    pub(crate) fn register_host_outer_security<F>(
        &self,
        owner: &'static str,
        rank: usize,
        transform: F,
    ) -> PluginResult
    where
        F: FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static,
    {
        self.register_with_substage(owner, 0, rank, HttpStage::Security, transform)
    }

    fn register_with_substage<F>(
        &self,
        owner: &'static str,
        substage: u8,
        rank: usize,
        stage: HttpStage,
        transform: F,
    ) -> PluginResult
    where
        F: FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static,
    {
        let mut state = self.state.lock();
        if state.sealed {
            return Err(PluginError::HttpPipelineSealed { plugin: owner });
        }
        let duplicate = state.registrations.iter().find(|registration| {
            registration.stage == stage
                && registration.substage == substage
                && (stage.is_singleton() || registration.owner == owner)
        });
        if let Some(previous) = duplicate {
            return if stage.is_singleton() {
                Err(PluginError::DuplicateHttpStage {
                    stage,
                    first: previous.owner,
                    second: owner,
                })
            } else {
                Err(PluginError::DuplicateHttpRegistration {
                    plugin: owner,
                    stage,
                })
            };
        }
        state.registrations.push(HttpRegistration {
            owner,
            substage,
            rank,
            stage,
            transform: Box::new(transform),
        });
        Ok(())
    }

    pub(crate) fn seal(&self) -> PluginResult<SealedHttpPipeline> {
        let mut state = self.state.lock();
        if state.sealed {
            return Err(PluginError::HttpPipelineAlreadySealed);
        }
        state.sealed = true;
        let mut registrations = std::mem::take(&mut state.registrations);
        registrations.sort_by_key(|registration| {
            (registration.stage, registration.substage, registration.rank)
        });
        Ok(SealedHttpPipeline { registrations })
    }
}

pub struct SealedHttpPipeline {
    registrations: Vec<HttpRegistration>,
}

impl SealedHttpPipeline {
    /// 是否已有插件登记 `HttpStage::ErrorPages`（如 `TemplatesPlugin::with_error_pages`）。
    pub fn has_error_pages(&self) -> bool {
        self.registrations
            .iter()
            .any(|registration| registration.stage == HttpStage::ErrorPages)
    }

    /// 按固定 stage 与 Plugin dependency rank 应用全部 transform。
    pub fn apply(self, graphs: PublicHttpGraphs) -> PublicHttpGraphs {
        self.apply_inner(graphs, false)
    }

    /// 按固定 stage 应用全部 transform；在认证与授权阶段仅包裹已注册路由，使 SPA fallback 可匿名加载同时仍经 Security/Session/ErrorPages。
    pub fn apply_with_public_fallback(self, graphs: PublicHttpGraphs) -> PublicHttpGraphs {
        self.apply_inner(graphs, true)
    }

    fn apply_inner(self, mut graphs: PublicHttpGraphs, public_fallback: bool) -> PublicHttpGraphs {
        for registration in self.registrations.into_iter().rev() {
            if registration.stage < HttpStage::Authentication {
                graphs = graphs.materialize_overlays();
            }
            graphs.route_layer_http = public_fallback
                && matches!(
                    registration.stage,
                    HttpStage::Authentication | HttpStage::Authorization
                );
            let transform = registration.transform;
            graphs = match catch_unwind(AssertUnwindSafe(move || transform(graphs))) {
                Ok(graphs) => graphs,
                // host 只能在整张 graph 外层捕获路由冲突 panic，owner 只有这里知道。
                Err(payload) => std::panic::panic_any(format!(
                    "{} http_transform: {}",
                    registration.owner,
                    crate::transport::panic_message(payload.as_ref())
                )),
            };
            if !public_fallback {
                graphs = graphs.materialize_overlays();
            }
        }
        graphs.route_layer_http = false;
        graphs.materialize_overlays()
    }
}
