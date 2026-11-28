use super::{RateLimiter, RateQuota};
use kxed_core::{AppCtx, AppErr};
use kxed_runtime::procedure::{LayerKey, ProcedureDescriptor, ProcedureLayer, ProcedureLayers};
use std::any::Any;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// procedure 属性 `rate_limit = QUOTA` 的运行时拦截层：按调用方 `(guard, subject, tenant)` 或匿名客户端 IP 计数，超额返回带 `Retry-After` 的 429 `rate_limited`。
pub(crate) struct ProcedureRateLimit {
    limiter: Arc<RateLimiter>,
}

pub(crate) fn layers(limiter: RateLimiter) -> ProcedureLayers {
    ProcedureLayers::new().with(
        "rate_limit",
        ProcedureRateLimit {
            limiter: Arc::new(limiter),
        },
    )
}

impl ProcedureLayer for ProcedureRateLimit {
    fn accepts(&self, argument: &(dyn Any + Send + Sync)) -> Result<(), String> {
        if argument.is::<RateQuota>() {
            Ok(())
        } else {
            Err("expects a RateQuota, e.g. `const EXPORT: RateQuota = RateQuota::per_hour(\"orders.export\", 10, 3);`".to_owned())
        }
    }

    fn describe(&self, argument: &(dyn Any + Send + Sync)) -> Option<serde_json::Value> {
        let quota = argument.downcast_ref::<RateQuota>()?;
        Some(serde_json::json!({
            "name": quota.name,
            "count": quota.count,
            "period_secs": quota.period.as_secs(),
            "burst": quota.burst,
        }))
    }

    fn before<'a>(
        &'a self,
        _ctx: &'a AppCtx,
        _procedure: &'static ProcedureDescriptor,
        key: &'a LayerKey,
        argument: &'static (dyn Any + Send + Sync),
    ) -> Pin<Box<dyn Future<Output = Result<(), AppErr>> + Send + 'a>> {
        Box::pin(async move {
            let quota = argument
                .downcast_ref::<RateQuota>()
                .ok_or_else(|| AppErr::wiring("rate_limit expects a RateQuota"))?;
            self.limiter
                .check(quota, &key.as_text())
                .await
                .map_err(AppErr::from)
        })
    }
}
