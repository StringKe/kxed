use super::catch_route_conflict;
use super::reserved::reserved_methods;
use crate::plugin::{PluginError, PluginResult};
use axum::Router;
use parking_lot::Mutex;
use std::sync::Arc;

/// 运维端口上框架自己的路径：三个探针与 `stat --remote` 读的 `/stat`。
const MANAGEMENT_PATHS: [&str; 4] = ["/healthz", "/readyz", "/metrics", "/stat"];

/// plugin 在运维端口（`server.management.bind`）挂端点的入口，以 framework state 提供；`start` 里登记，业务端口不挂这些路由。
/// 运维端口不带认证，也不经 Security、Session 与 Auth：只放运维读数，返回内容由 plugin 自己脱敏；没有配置运维端口时这些路由不对外提供。
#[derive(Clone, Default)]
pub struct ManagementRoutes {
    inner: Arc<Mutex<Registered>>,
}

#[derive(Default)]
struct Registered {
    router: Router,
    count: usize,
    sealed: bool,
}

impl ManagementRoutes {
    /// 路径与已登记的路由或框架自己的运维路径重复时返回错误，host 进入 `ready` 之后再登记同样返回错误。
    pub fn merge(&self, router: Router) -> PluginResult {
        let mut registered = self.inner.lock();
        if registered.sealed {
            return Err(PluginError::message(
                "management routes were already sealed; register them in Plugin::start",
            ));
        }
        let claimed = catch_route_conflict(|| drop(framework_paths().merge(router.clone())));
        if claimed.is_err() {
            return Err(PluginError::message(
                "a plugin management route claimed a kxed path: /healthz, /readyz, /metrics and /stat are reserved",
            ));
        }
        let current = registered.router.clone();
        registered.router = catch_route_conflict(|| current.merge(router)).map_err(|panic| {
            PluginError::message(format!("management routes conflict: {panic}"))
        })?;
        registered.count += 1;
        Ok(())
    }

    /// host 在全部 `start` 之后调用一次，取走合并后的路由与登记次数；再次调用返回错误。
    pub fn seal(&self) -> PluginResult<(Router, usize)> {
        let mut registered = self.inner.lock();
        if registered.sealed {
            return Err(PluginError::message(
                "management routes were already sealed",
            ));
        }
        registered.sealed = true;
        Ok((std::mem::take(&mut registered.router), registered.count))
    }
}

/// `any` 只登记 fallback，与具体方法 merge 不冲突；逐个占住全部方法，任何方法的同路径登记才会被拒。
fn framework_paths() -> Router {
    MANAGEMENT_PATHS
        .into_iter()
        .fold(Router::new(), |router, path| {
            router.route(path, reserved_methods())
        })
}

#[cfg(test)]
mod tests {
    use super::ManagementRoutes;
    use axum::routing::{get, post};
    use axum::Router;

    #[test]
    fn routes_merge_until_sealed_and_never_take_framework_paths() {
        let routes = ManagementRoutes::default();
        let inspect = || Router::new().route("/inspect/requests", get(|| async { "[]" }));
        routes.merge(inspect()).unwrap();
        let duplicate = routes.merge(inspect()).unwrap_err().to_string();
        assert!(duplicate.contains("conflict"), "{duplicate}");
        for (path, method) in [
            ("/stat", get(|| async { "" })),
            ("/metrics", post(|| async { "" })),
        ] {
            let taken = routes.merge(Router::new().route(path, method));
            let error = taken.unwrap_err().to_string();
            assert!(error.contains("reserved"), "{path}: {error}");
        }
        let (_router, count) = routes.seal().unwrap();
        assert_eq!(count, 1);
        assert!(routes.seal().is_err());
        assert!(routes.merge(Router::new()).is_err());
    }
}
