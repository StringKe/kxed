//! Task handler 取共享 state 与 HTTP handler 同一写法 `ctx.require_state`，结论与 `ctx.app()` 上的同名方法相同。

use crate::{MapCtx, ReduceCtx, TaskCtx};
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

impl TaskCtx {
    pub fn state<S: Send + Sync + 'static>(&self) -> Option<Arc<S>> {
        AsRef::<AppCtx>::as_ref(self).state::<S>()
    }

    /// 缺失时返回 500 并写出缺少的类型名，与 [`AppCtx::require_state`] 相同。
    #[track_caller]
    pub fn require_state<S: Send + Sync + 'static>(&self) -> Result<Arc<S>, AppErr> {
        AsRef::<AppCtx>::as_ref(self).require_state::<S>()
    }
}

impl<C> MapCtx<C> {
    pub fn state<S: Send + Sync + 'static>(&self) -> Option<Arc<S>> {
        AsRef::<AppCtx>::as_ref(self).state::<S>()
    }

    #[track_caller]
    pub fn require_state<S: Send + Sync + 'static>(&self) -> Result<Arc<S>, AppErr> {
        AsRef::<AppCtx>::as_ref(self).require_state::<S>()
    }
}

impl<T> ReduceCtx<T> {
    pub fn state<S: Send + Sync + 'static>(&self) -> Option<Arc<S>> {
        AsRef::<AppCtx>::as_ref(self).state::<S>()
    }

    #[track_caller]
    pub fn require_state<S: Send + Sync + 'static>(&self) -> Result<Arc<S>, AppErr> {
        AsRef::<AppCtx>::as_ref(self).require_state::<S>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::{Cancellation, TaskOrigin};
    use crate::{InstanceTrigger, TaskId, TaskMode};
    use kxed_core::plugin::AppState;

    struct Mailer(&'static str);

    fn task_ctx(state: AppState) -> TaskCtx {
        TaskCtx {
            id: TaskId::from_bytes([7; 16]),
            attempt: 1,
            mode: TaskMode::Normal,
            origin: TaskOrigin::Instance(InstanceTrigger::Now),
            deadline: None,
            cancellation: Arc::new(Cancellation::new(None)),
            idempotency_key: None,
            app: AppCtx::new(state),
            actor: kxed_core::audit::Actor::system(),
        }
    }

    #[test]
    fn task_context_reads_the_same_state_as_its_app_context() {
        let ctx = task_ctx(AppState::with_framework_state(Mailer("smtp")).unwrap());
        assert_eq!(ctx.require_state::<Mailer>().unwrap().0, "smtp");
        assert!(ctx.state::<String>().is_none());
        let missing = ctx.require_state::<String>().unwrap_err();
        assert_eq!(
            missing.status(),
            ctx.app().require_state::<String>().unwrap_err().status()
        );
    }

    /// 缺失 state 的 error 日志 `at` 要指向业务调用行，而不是这层转发。
    #[test]
    fn missing_state_logs_the_task_handler_call_site() {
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

        let ctx = task_ctx(AppState::default());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let line = tracing::subscriber::with_default(Capture(seen.clone()), || {
            kxed_core::testing::pin_callsite_interest();
            let line = line!() + 1;
            assert!(ctx.require_state::<Mailer>().is_err());
            line
        });
        let expected = format!("{}:{line}:", file!());
        let seen = seen.lock().unwrap();
        assert!(seen.iter().any(|at| at.starts_with(&expected)), "{seen:?}");
    }
}
