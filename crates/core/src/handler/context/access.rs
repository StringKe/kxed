use super::AppCtx;
use crate::access::Grants;
use crate::{AppErr, ConfigError, ConfigSection, Identity};
use std::future::Future;
use std::sync::Arc;

/// 所有上下文读依赖、配置与权限判定的唯一入口，对任何 `AsRef<AppCtx>` 生效；facade prelude 匿名引入。
/// 不用 `Deref<Target = AppCtx>`：Task 与 Resident 上下文没有 request，`identity` 等方法会静默返回空；
/// 这里只放 `require_*` 与 `grants*`，没有 request 时它们明确返回 401。
pub trait AppCtxAccess {
    /// 传给只收 `&AppCtx` 的业务辅助函数时用。
    fn app(&self) -> &AppCtx;

    fn state<T>(&self) -> Option<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.app().state::<T>()
    }

    /// 缺失返回 500、code `state_missing`，日志写出类型名与业务调用行。
    #[track_caller]
    fn require_state<T>(&self) -> Result<Arc<T>, AppErr>
    where
        T: Send + Sync + 'static,
    {
        self.app().require_state::<T>()
    }

    fn config<T>(&self) -> Result<Arc<T>, ConfigError>
    where
        T: ConfigSection,
    {
        self.app().config::<T>()
    }

    /// 本进程的配置环境，按环境区分行为时读它，不必取 `ConfigRepository` state。
    fn environment(&self) -> Result<String, ConfigError> {
        self.app().environment()
    }

    /// 没有身份 401，认证存储不可用 503。WebSocket 连接上每次调用都按认证记录复查，升级后的登出与撤销返回 401。
    fn require_identity(&self) -> impl Future<Output = Result<Arc<Identity>, AppErr>> + Send {
        self.app().require_identity()
    }

    fn require_identity_for(
        &self,
        guard: &str,
    ) -> impl Future<Output = Result<Arc<Identity>, AppErr>> + Send {
        self.app().require_identity_for(guard)
    }

    /// primary guard 身份的角色与权限，来源是 `AuthPlugin::with_access` 注册的 `GuardAccess`。
    fn grants(&self) -> impl Future<Output = Result<Grants, AppErr>> + Send {
        self.app().grants()
    }

    fn grants_for(&self, guard: &str) -> impl Future<Output = Result<Grants, AppErr>> + Send {
        self.app().grants_for(guard)
    }

    /// 缺少角色 403；没有身份 401。
    fn require_role(&self, role: &str) -> impl Future<Output = Result<(), AppErr>> + Send {
        self.app().require_role(role)
    }

    fn require_permission(
        &self,
        permission: &str,
    ) -> impl Future<Output = Result<(), AppErr>> + Send {
        self.app().require_permission(permission)
    }

    /// 按 `App::policy` 登记的 Policy 判定：`Deny` 403，`NotFound` 404，`Unavailable` 503，未登记 500 `policy_missing`；没有请求的上下文 401。
    #[track_caller]
    fn authorize<'a, R>(
        &'a self,
        action: &'a str,
        resource: &'a R,
    ) -> impl Future<Output = Result<(), AppErr>> + Send + 'a
    where
        R: Send + Sync + 'static,
    {
        self.app().authorize(action, resource)
    }

    /// `Allow` 为 true，`Deny`、`NotFound` 与没有身份为 false；依赖故障与未登记仍是错误。
    #[track_caller]
    fn can<'a, R>(
        &'a self,
        action: &'a str,
        resource: &'a R,
    ) -> impl Future<Output = Result<bool, AppErr>> + Send + 'a
    where
        R: Send + Sync + 'static,
    {
        self.app().can(action, resource)
    }

    #[track_caller]
    fn inspect<'a, R>(
        &'a self,
        action: &'a str,
        resource: &'a R,
    ) -> impl Future<Output = Result<crate::access::Decision, AppErr>> + Send + 'a
    where
        R: Send + Sync + 'static,
    {
        self.app().inspect(action, resource)
    }
}

impl<C> AppCtxAccess for C
where
    C: AsRef<AppCtx> + ?Sized,
{
    fn app(&self) -> &AppCtx {
        self.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::AppState;
    use crate::ConfigLoader;
    use axum::http::StatusCode;

    struct Probe(AppCtx);

    impl AsRef<AppCtx> for Probe {
        fn as_ref(&self) -> &AppCtx {
            &self.0
        }
    }

    struct Mailer(&'static str);

    #[derive(serde::Deserialize)]
    struct ProbeConfig {
        limit: usize,
    }

    impl ConfigSection for ProbeConfig {
        const NAMESPACE: &'static str = "access_probe";

        fn defaults() -> serde_json::Value {
            serde_json::json!({"limit": 9})
        }
    }

    fn probe() -> Probe {
        let state = AppState::with_framework_state(Mailer("smtp")).unwrap();
        state
            .insert("test", ConfigLoader::testing().load().unwrap())
            .unwrap();
        Probe(AppCtx::new(state))
    }

    #[test]
    fn any_context_reads_the_same_state_and_config_as_its_app_context() {
        let ctx = probe();
        assert!(std::ptr::eq(ctx.app(), &ctx.0));
        assert_eq!(ctx.require_state::<Mailer>().unwrap().0, "smtp");
        assert!(Arc::ptr_eq(
            &ctx.state::<Mailer>().unwrap(),
            &ctx.0.state::<Mailer>().unwrap()
        ));
        assert!(ctx.state::<String>().is_none());
        assert_eq!(ctx.config::<ProbeConfig>().unwrap().limit, 9);
        assert_eq!(ctx.app().config::<ProbeConfig>().unwrap().limit, 9);
        assert_eq!(ctx.environment().unwrap(), "test");

        let missing = ctx.require_state::<String>().unwrap_err();
        assert_eq!(missing.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(missing.code(), Some("state_missing"));
        assert_eq!(missing, ctx.0.require_state::<String>().unwrap_err());
    }

    struct Admins;

    impl crate::access::GuardAccess for Admins {
        async fn grants(&self, _: &Identity) -> Result<Grants, crate::access::AccessError> {
            Ok(Grants::new(["admin"], ["notes.*"])?)
        }
    }

    fn signed_in() -> Probe {
        let state = AppState::default();
        let mut registry = crate::access::GuardAccessRegistry::new();
        let guard = crate::GuardName::new("user").unwrap();
        assert!(registry.register(
            guard.clone(),
            crate::access::SharedGuardAccess::new(Admins),
            std::time::Duration::from_secs(5)
        ));
        state.insert("test", registry).unwrap();
        let request = crate::RequestContext::new("request", state);
        let identity = Identity::new(guard, "7", "session").unwrap();
        request.set_identity(Arc::new(identity)).unwrap();
        Probe(AppCtx::with_request(request))
    }

    fn send<T: Send>(value: T) -> T {
        value
    }

    #[tokio::test]
    async fn any_context_checks_roles_and_permissions_like_its_app_context() {
        let ctx = signed_in();
        assert_eq!(send(ctx.require_identity()).await.unwrap().subject(), "7");
        assert!(ctx.require_identity_for("api").await.is_err());
        send(ctx.require_role("admin")).await.unwrap();
        ctx.require_permission("notes.create").await.unwrap();
        assert!(ctx.grants().await.unwrap().has_role("admin"));
        assert!(ctx.grants_for("user").await.unwrap().has_role("admin"));
        let denied = ctx.require_role("owner").await.unwrap_err();
        assert_eq!(denied, AppErr::forbidden());
        let denied = ctx.require_permission("billing.read").await.unwrap_err();
        assert_eq!(denied.status(), StatusCode::FORBIDDEN);

        let detached = Probe(AppCtx::new(AppState::default()));
        assert_eq!(
            detached.require_role("admin").await.unwrap_err(),
            AppErr::unauthorized()
        );
        assert_eq!(
            detached.require_identity().await.unwrap_err(),
            AppErr::unauthorized()
        );
    }

    #[test]
    fn config_without_a_repository_is_unavailable() {
        let ctx = Probe(AppCtx::new(AppState::default()));
        assert!(matches!(
            ctx.config::<ProbeConfig>(),
            Err(ConfigError::Unavailable)
        ));
        assert!(matches!(ctx.environment(), Err(ConfigError::Unavailable)));
    }

    /// 经 trait 默认方法与 `AppCtx` 固有方法两层转发后，日志 `at` 仍要指向业务调用行。
    #[test]
    fn missing_state_logs_the_business_call_site() {
        use std::sync::Mutex;
        use tracing::field::{Field, Visit};

        struct At(Arc<Mutex<Vec<String>>>);
        impl Visit for At {
            fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
                if field.name() == "at" {
                    self.0.lock().unwrap().push(format!("{value:?}"));
                }
            }
        }
        struct Capture(Arc<Mutex<Vec<String>>>);
        impl tracing::Subscriber for Capture {
            fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
                *metadata.level() == tracing::Level::ERROR
            }
            fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
                tracing::span::Id::from_u64(1)
            }
            fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
            fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
            fn event(&self, event: &tracing::Event<'_>) {
                event.record(&mut At(self.0.clone()));
            }
            fn enter(&self, _: &tracing::span::Id) {}
            fn exit(&self, _: &tracing::span::Id) {}
        }

        let ctx = Probe(AppCtx::new(AppState::default()));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let line = tracing::subscriber::with_default(Capture(seen.clone()), || {
            crate::testing::pin_callsite_interest();
            let line = line!() + 1;
            assert!(ctx.require_state::<Mailer>().is_err());
            line
        });
        let expected = format!("{}:{line}:", file!());
        let seen = seen.lock().unwrap();
        assert!(seen.iter().any(|at| at.starts_with(&expected)), "{seen:?}");
    }
}
