//! Task handler 取共享 state 与 HTTP handler 同一写法 `ctx.require_state`，结论与 `ctx.app()` 上的同名方法相同。

use crate::{MapCtx, ReduceCtx, TaskCtx};
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

impl TaskCtx {
    pub fn state<S: Send + Sync + 'static>(&self) -> Option<Arc<S>> {
        AsRef::<AppCtx>::as_ref(self).state::<S>()
    }

    /// 缺失时返回 500 并写出缺少的类型名，与 [`AppCtx::require_state`] 相同。
    pub fn require_state<S: Send + Sync + 'static>(&self) -> Result<Arc<S>, AppErr> {
        AsRef::<AppCtx>::as_ref(self).require_state::<S>()
    }
}

impl<C> MapCtx<C> {
    pub fn state<S: Send + Sync + 'static>(&self) -> Option<Arc<S>> {
        AsRef::<AppCtx>::as_ref(self).state::<S>()
    }

    pub fn require_state<S: Send + Sync + 'static>(&self) -> Result<Arc<S>, AppErr> {
        AsRef::<AppCtx>::as_ref(self).require_state::<S>()
    }
}

impl<T> ReduceCtx<T> {
    pub fn state<S: Send + Sync + 'static>(&self) -> Option<Arc<S>> {
        AsRef::<AppCtx>::as_ref(self).state::<S>()
    }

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

    #[test]
    fn task_context_reads_the_same_state_as_its_app_context() {
        let state = AppState::with_framework_state(Mailer("smtp")).unwrap();
        let ctx = TaskCtx {
            id: TaskId::from_bytes([7; 16]),
            attempt: 1,
            mode: TaskMode::Normal,
            origin: TaskOrigin::Instance(InstanceTrigger::Now),
            deadline: None,
            cancellation: Arc::new(Cancellation::new(None)),
            idempotency_key: None,
            app: AppCtx::new(state),
            actor: kxed_core::audit::Actor::system(),
        };
        assert_eq!(ctx.require_state::<Mailer>().unwrap().0, "smtp");
        assert!(ctx.state::<String>().is_none());
        let missing = ctx.require_state::<String>().unwrap_err();
        assert_eq!(
            missing.status(),
            ctx.app().require_state::<String>().unwrap_err().status()
        );
    }
}
