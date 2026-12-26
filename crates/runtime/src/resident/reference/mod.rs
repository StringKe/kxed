//! 指向有状态常驻实体的可寻址客户端引用 [`ResidentRef`]。

mod remote;
mod retry;
mod support;
mod target;
#[cfg(test)]
mod tests;
mod typed;

pub use typed::{ResidentCallFuture, ResidentNotifyFuture};

use crate::resident::error::{ResidentCallError, ResidentError};
use crate::resident::metrics::CallOutcome;
use crate::resident::service::ResidentService;
use crate::resident::{Resident, ResidentId, ResidentIdError};
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;
use support::map_resident_error;
use target::Target;

/// 指向特定 `R` 实例的无生命周期客户端句柄，可低开销克隆并跨 `.await` 持有。
/// 每次操作按当前放置视图路由到本地或远端归属节点；非法 `id` 或未就绪运行期推迟至实际调用时返回对应错误。
pub struct ResidentRef<R: Resident> {
    service: Option<Arc<ResidentService>>,
    id: Result<ResidentId, ResidentIdError>,
    _marker: PhantomData<fn() -> R>,
}

impl<R: Resident> ResidentRef<R> {
    pub(crate) fn new(
        service: Option<Arc<ResidentService>>,
        id: Result<ResidentId, ResidentIdError>,
    ) -> Self {
        Self {
            service,
            id,
            _marker: PhantomData,
        }
    }

    /// 返回经过校验的实体标识；构造时传入非法字符串则返回 `None`。
    pub fn id(&self) -> Option<&ResidentId> {
        self.id.as_ref().ok()
    }

    /// 先校验请求侧 `id`（400）再校验宿主运行期状态（503）。
    fn target(&self) -> Result<Target<'_, R>, ResidentError> {
        let id = self
            .id
            .as_ref()
            .map_err(|error| ResidentError::InvalidId(*error))?;
        let service = self.service.as_ref().ok_or(ResidentError::Closed)?;
        if !service.is_closed() && !service.is_activated() {
            return Err(ResidentError::Unavailable);
        }
        Ok(Target::new(service, id))
    }

    async fn call_until_raw(
        &self,
        call: R::Call,
        deadline: Option<Duration>,
    ) -> Result<R::Reply, ResidentCallError<R::Error>> {
        match self.target() {
            Ok(target) => {
                target.record_origin();
                let deadline = deadline.unwrap_or(target.service.settings().call_timeout);
                target.call_retrying(call, deadline).await
            }
            Err(error) => Err(map_resident_error(error)),
        }
    }

    pub(super) fn record_call_outcome<T>(&self, result: &Result<T, ResidentCallError<R::Error>>) {
        if let Some(service) = &self.service {
            service.metrics().record_call(CallOutcome::of(result));
        }
    }

    async fn notify_raw(&self, call: R::Call) -> Result<(), ResidentCallError<R::Error>> {
        match self.target() {
            Ok(target) => target.notify_raw(call).await,
            Err(error) => Err(map_resident_error(error)),
        }
    }

    /// 请求停用本进程上已激活的该实体实例；本地未激活时直接返回 `Ok(false)` 且不会触发冷激活或转发至远端节点。
    /// 停用请求排在已入队调用之后按序执行，最多等待 `residents.call_timeout`。
    pub async fn stop(&self) -> Result<bool, ResidentCallError<R::Error>> {
        match self.target() {
            Ok(target) => target.stop().await,
            Err(error) => Err(map_resident_error(error)),
        }
    }

    /// 只读查询当前放置视图是否将该实体判定为归属本进程，不触发接管门控或冷激活；视图未就绪或降级时返回 `Err(ResidentError::Unavailable)`。
    pub fn is_owned_local(&self) -> Result<bool, ResidentError> {
        self.target()?.is_owned_local()
    }

    /// 当该实体归属本进程时确保其已完成激活，不投递业务消息；已激活或成功激活返回 `Ok(true)`，归属其他节点返回 `Ok(false)`。
    pub async fn ensure_active(&self) -> Result<bool, ResidentCallError<R::Error>> {
        match self.target() {
            Ok(target) => target.ensure_active().await,
            Err(error) => Err(map_resident_error(error)),
        }
    }
}

impl<R: Resident> Clone for ResidentRef<R> {
    fn clone(&self) -> Self {
        Self {
            service: self.service.clone(),
            id: self.id.clone(),
            _marker: PhantomData,
        }
    }
}
