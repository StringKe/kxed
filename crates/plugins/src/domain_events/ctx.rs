use crate::domain_events::service::DomainEvents;
use kxed_core::AppCtx;

/// 在 [`AppCtx`] 上暴露跨服务领域事件入口 `ctx.domain_events()`。
pub trait AppCtxDomainEvents {
    fn domain_events(&self) -> DomainEvents;
}

impl AppCtxDomainEvents for AppCtx {
    fn domain_events(&self) -> DomainEvents {
        self.app_state()
            .get::<DomainEvents>()
            .map_or_else(DomainEvents::unconfigured, |svc| (*svc).clone())
    }
}
