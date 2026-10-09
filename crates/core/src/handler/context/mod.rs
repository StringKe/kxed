mod access;

pub use access::AppCtxAccess;

use crate::access::{Grants, GuardAccessRegistry};
use crate::handler::AppErr;
use crate::plugin::AppState;
use crate::{ConfigError, ConfigRepository, ConfigSection, Identity, IdentitySet, RequestContext};
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use std::sync::Arc;

/// handler 与 plugin 共用的应用上下文。只带 `AppState` 与可选的 `RequestContext`，
/// 让第三方 plugin 依赖 kxed-core 就能取到 state、config 与 identity。
#[derive(Clone)]
pub struct AppCtx {
    request: Option<RequestContext>,
    state: AppState,
}

impl AppCtx {
    /// 构造没有 request scope 的上下文，供 lifecycle 与后台任务使用。
    pub fn new(state: AppState) -> Self {
        Self {
            request: None,
            state,
        }
    }

    /// 从 request 构造上下文，state 直接沿用该 request 携带的同一份 `AppState`。
    pub fn with_request(request: RequestContext) -> Self {
        let state = request.app_state();
        Self {
            request: Some(request),
            state,
        }
    }

    /// 从框架准入时写进请求扩展的 `RequestContext` 构造，与 handler 参数 `AppCtx` 同一结论；
    /// tonic 生成的 service 只拿到 `tonic::Request`，用 `request.extensions()` 调它。
    pub fn from_extensions(extensions: &axum::http::Extensions) -> Result<Self, AppErr> {
        extensions
            .get::<RequestContext>()
            .cloned()
            .map(Self::with_request)
            .ok_or_else(AppErr::request_context_unavailable)
    }

    pub fn app_state(&self) -> AppState {
        self.state.clone()
    }

    pub fn state<T>(&self) -> Option<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.state.get::<T>()
    }

    /// 缺失是装配错误而不是请求错误：返回 500、code `state_missing`，类型名只写日志。
    #[track_caller]
    pub fn require_state<T>(&self) -> Result<Arc<T>, AppErr>
    where
        T: Send + Sync + 'static,
    {
        match self.state::<T>() {
            Some(state) => Ok(state),
            None => Err(AppErr::internal(format_args!(
                "state {} is not installed; provide it with App::new().provide(value) or a Plugin that calls PluginRun::provide",
                std::any::type_name::<T>()
            ))
            .with_code("state_missing")),
        }
    }

    pub fn config<T>(&self) -> std::result::Result<Arc<T>, ConfigError>
    where
        T: ConfigSection,
    {
        let repository = self
            .state::<ConfigRepository>()
            .ok_or(ConfigError::Unavailable)?;
        repository.section::<T>()
    }

    pub fn request_context(&self) -> Option<&RequestContext> {
        self.request.as_ref()
    }

    pub fn identity(&self) -> Option<Arc<Identity>> {
        self.request.as_ref()?.identity()
    }

    pub fn identity_for(&self, guard: &str) -> Option<Arc<Identity>> {
        self.request.as_ref()?.identity_for(guard)
    }

    pub fn identities(&self) -> Option<&IdentitySet> {
        self.request.as_ref()?.identities()
    }

    /// primary guard 的认证存储暂时不可用，身份因此缺席。
    pub fn identity_unavailable(&self) -> bool {
        self.request
            .as_ref()
            .is_some_and(RequestContext::identity_unavailable)
    }

    pub fn identity_unavailable_for(&self, guard: &str) -> bool {
        self.request
            .as_ref()
            .is_some_and(|request| request.identity_unavailable_for(guard))
    }

    /// primary guard 身份的角色与权限；没有身份时返回 401，认证存储不可用导致身份缺席时返回 503。
    pub async fn grants(&self) -> Result<Grants, AppErr> {
        self.grants_of(self.identity(), self.identity_unavailable())
            .await
    }

    pub async fn grants_for(&self, guard: &str) -> Result<Grants, AppErr> {
        self.grants_of(
            self.identity_for(guard),
            self.identity_unavailable_for(guard),
        )
        .await
    }

    pub async fn require_role(&self, role: &str) -> Result<(), AppErr> {
        self.grants().await?.require_role(role)
    }

    pub async fn require_permission(&self, permission: &str) -> Result<(), AppErr> {
        self.grants().await?.require_permission(permission)
    }

    async fn grants_of(
        &self,
        identity: Option<Arc<Identity>>,
        unavailable: bool,
    ) -> Result<Grants, AppErr> {
        let Some(identity) = identity else {
            return Err(if unavailable {
                AppErr::authentication_unavailable()
            } else {
                AppErr::unauthorized()
            });
        };
        let Some(registry) = self.state::<GuardAccessRegistry>() else {
            return Ok(Grants::default());
        };
        registry
            .grants_detailed(&identity)
            .await
            .map_err(|failure| {
                // 503 对外不带原因；只用 require_* 的应用靠这条日志看到是哪个 guard 的授权依赖故障。
                let guard = identity.guard();
                if let Some(suppressed) = registry.admit_unavailable_log(guard.as_str()) {
                    tracing::warn!(
                        guard = %guard,
                        error = %failure.error,
                        timed_out = failure.timed_out,
                        elapsed = ?failure.elapsed,
                        suppressed,
                        "authorization unavailable"
                    );
                }
                AppErr::authorization_unavailable()
            })
    }
}

/// [`AppCtxAccess`] 与各能力的扩展 trait 都对 `AsRef<AppCtx>` 实现，任何上下文都能直接调用。
impl AsRef<AppCtx> for AppCtx {
    fn as_ref(&self) -> &AppCtx {
        self
    }
}

/// `#[tracing::instrument]` 记录全部参数，`#[dispatch]` 首参是 `&AppCtx`，只输出是否带 request scope。
impl std::fmt::Debug for AppCtx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppCtx")
            .field("request_scoped", &self.request.is_some())
            .finish_non_exhaustive()
    }
}

impl<S> FromRequestParts<S> for AppCtx
where
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> std::result::Result<Self, Self::Rejection> {
        Self::from_extensions(&parts.extensions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ConfigLoader;
    use axum::http::StatusCode;

    #[derive(serde::Deserialize)]
    struct ProbeConfig {
        limit: usize,
    }

    impl ConfigSection for ProbeConfig {
        const NAMESPACE: &'static str = "handler_probe";

        fn defaults() -> serde_json::Value {
            serde_json::json!({"limit": 7})
        }
    }

    #[test]
    fn request_scoped_and_detached_contexts_share_one_app_state() {
        let state = AppState::default();
        state
            .insert("test", ConfigLoader::testing().load().unwrap())
            .unwrap();
        let request = RequestContext::new("request", state.clone());
        let guard = crate::GuardName::new("user").unwrap();
        let identity = Arc::new(Identity::new(guard, "subject", "session").unwrap());
        request.set_identity(identity.clone()).unwrap();

        let scoped = AppCtx::with_request(request);
        assert!(scoped.request_context().is_some());
        assert!(Arc::ptr_eq(&scoped.identity().unwrap(), &identity));
        assert!(Arc::ptr_eq(
            &scoped.identity_for("user").unwrap(),
            &identity
        ));
        assert_eq!(scoped.identities().unwrap().len(), 1);
        assert_eq!(scoped.config::<ProbeConfig>().unwrap().limit, 7);

        let detached = AppCtx::new(state);
        assert!(detached.request_context().is_none());
        assert!(detached.identity().is_none());
        assert_eq!(detached.config::<ProbeConfig>().unwrap().limit, 7);
    }

    struct Installed(u8);
    #[derive(Debug)]
    struct Absent;

    #[test]
    fn require_state_returns_the_shared_value_or_a_fixed_internal_error() {
        let state = AppState::default();
        state.insert("test", Installed(3)).unwrap();
        let ctx = AppCtx::new(state.clone());
        let installed = ctx.require_state::<Installed>().unwrap();
        assert_eq!(installed.0, 3);
        assert!(Arc::ptr_eq(&installed, &state.get::<Installed>().unwrap()));

        let error = ctx.require_state::<Absent>().unwrap_err();
        assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(error.code(), Some("state_missing"));
        assert_eq!(error.to_string(), "internal error");
    }

    #[tokio::test]
    async fn grants_without_an_identity_answer_coded_rejections() {
        let anonymous = AppCtx::with_request(RequestContext::new("request", AppState::default()));
        let error = anonymous.require_role("admin").await.unwrap_err();
        assert_eq!(error, AppErr::unauthorized());
        assert_eq!(error.status(), StatusCode::UNAUTHORIZED);

        let request = RequestContext::new("request", AppState::default());
        let mut identities = IdentitySet::new(Some(crate::GuardName::new("user").unwrap()));
        identities.mark_unavailable(crate::GuardName::new("user").unwrap());
        request.set_identities(identities).unwrap();
        let error = AppCtx::with_request(request).grants().await.unwrap_err();
        assert_eq!(error, AppErr::authentication_unavailable());
        assert_eq!(error.code(), Some("authentication_unavailable"));
    }

    #[test]
    fn from_extensions_reads_the_admitted_request_or_answers_503() {
        let mut extensions = axum::http::Extensions::new();
        let error = AppCtx::from_extensions(&extensions).unwrap_err();
        assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(error.code(), Some("request_context_unavailable"));

        extensions.insert(RequestContext::new("r-1", AppState::default()));
        let ctx = AppCtx::from_extensions(&extensions).unwrap();
        assert_eq!(ctx.request_context().unwrap().request_id(), "r-1");
    }
}
