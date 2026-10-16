//! 业务持有的客户端句柄 [`ResidentRef`]。不带生命周期，可以自由跨 await
//! 点持有并 clone；克隆只复制 `Arc<ResidentService>` 与 `ResidentId`。

mod remote;
mod retry;
mod support;
mod target;
#[cfg(test)]
mod tests;
mod typed;

pub use typed::{ResidentCallFuture, ResidentNotifyFuture};

use crate::error::{ResidentCallError, ResidentError};
use crate::metrics::CallOutcome;
use crate::service::ResidentService;
use crate::{Resident, ResidentId, ResidentIdError};
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;
use support::map_resident_error;
use target::Target;

/// 指向一个具体 Resident 实例的客户端句柄；私有字段只包含
/// `ResidentId` 与 `Arc<ResidentService>`，不携带 `NodeId` 或 `Dest`。
/// 取句柄不会失败，id 非法或没有安装 `ResidentPlugin` 在调用时分别返回 `InvalidId` 与 `Closed`。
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

    /// 当前指向的实体标识；id 非法时为 `None`。
    pub fn id(&self) -> Option<&ResidentId> {
        self.id.as_ref().ok()
    }

    /// id 先于 service 检查：id 多半来自请求，同时出错时 400 比 503 更能说明问题。
    fn target(&self) -> Result<Target<'_, R>, ResidentError> {
        let id = self
            .id
            .as_ref()
            .map_err(|error| ResidentError::InvalidId(*error))?;
        let service = self.service.as_ref().ok_or(ResidentError::Closed)?;
        Ok(Target::new(service, id))
    }

    /// `deadline` 为 `None` 时取 `residents.call_timeout`。
    async fn call_until_raw(
        &self,
        call: R::Call,
        deadline: Option<Duration>,
    ) -> Result<R::Reply, ResidentCallError<R::Error>> {
        let result = match self.target() {
            Ok(target) => {
                target.record_origin();
                let deadline = deadline.unwrap_or(target.service.settings().call_timeout);
                target.call_retrying(call, deadline).await
            }
            Err(error) => Err(map_resident_error(error)),
        };
        if let Some(service) = &self.service {
            service.metrics().record_call(CallOutcome::of(&result));
        }
        result
    }

    async fn notify_raw(&self, call: R::Call) -> Result<(), ResidentCallError<R::Error>> {
        match self.target() {
            Ok(target) => target.notify_raw(call).await,
            Err(error) => Err(map_resident_error(error)),
        }
    }

    /// 请求 owner 停用该实体；实体当前不存在（未激活）直接返回 `Ok(false)`，不会为了停用而冷激活一个新实例。
    /// 只作用于本机——不重定向到远端 owner，业务要停用一个当前不在本机的实体需要自行在该 owner 进程上调用。
    /// 停用请求排在已入队的调用之后，等待回复最多 `residents.call_timeout`；超时返回 `Timeout`，请求仍留在邮箱里按序生效。
    pub async fn stop(&self) -> Result<bool, ResidentCallError<R::Error>> {
        match self.target() {
            Ok(target) => target.stop().await,
            Err(error) => Err(map_resident_error(error)),
        }
    }

    /// 这个 key 现在是否归本机。纯查询，不走接管门控、不 reserve、不装 slot，
    /// 因此不会触发冷激活；视图不可用时返回 `Unavailable` 而不是 `false`，
    /// 「不知道」与「确定不是我」对账号类业务是完全不同的结论。
    pub fn is_owned_locally(&self) -> Result<bool, ResidentError> {
        self.target()?.is_owned_locally()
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
