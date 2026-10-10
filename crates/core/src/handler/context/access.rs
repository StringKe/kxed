use super::AppCtx;
use crate::{AppErr, ConfigError, ConfigSection};
use std::sync::Arc;

/// 所有上下文读依赖与配置的唯一入口，对任何 `AsRef<AppCtx>` 生效；facade prelude 匿名引入。
/// 不用 `Deref<Target = AppCtx>`：Task 与 Resident 上下文没有 request，`identity` 等方法会静默返回空。
/// 缺省 `#[on]` 与 `#[dispatch]` 的 `&AppCtx` 同样没有 request，这一点由教程与 SPEC 第 5.1 节写明。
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
