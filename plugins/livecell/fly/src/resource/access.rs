use super::{ResourceContract, ResourceError, ResourceErrorKind};
use futures_util::{stream, StreamExt, TryStreamExt};
use kxed_livecell_sdui::Viewer;
use std::future::Future;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceOperation {
    List,
    Create,
    View,
    Update,
    Delete,
    /// 回收站：列表级放行时出现「回收站」切换，记录级放行时这一行可以恢复。
    Restore,
}

/// 默认无权限，公开资源也必须由 service 显式授权。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResourceAccess(u8);

impl ResourceAccess {
    pub const fn none() -> Self {
        Self(0)
    }

    /// 只含列表、新建、查看、修改与删除五项；`Restore` 要另写 `.allow(ResourceOperation::Restore)`。
    pub const fn all() -> Self {
        Self(0b11111)
    }

    pub const fn allow(self, operation: ResourceOperation) -> Self {
        Self(self.0 | (1 << operation as u8))
    }

    pub const fn allows(self, operation: ResourceOperation) -> bool {
        self.0 & (1 << operation as u8) != 0
    }

    pub fn require(self, operation: ResourceOperation) -> Result<Self, ResourceError> {
        if self.allows(operation) {
            Ok(self)
        } else {
            Err(ResourceError::builtin(
                ResourceErrorKind::Denied,
                "fly-operation-denied",
            ))
        }
    }
}

/// 一页记录、动作与 Panel 导航的裁决最多同时在途的数量。裁决通常要查数据库，
/// 不设上限时一次翻页或一次输入事件会占满连接池，拖慢同进程其他请求。
pub const AUTHORIZE_CONCURRENCY: usize = 8;

/// 按输入顺序返回结果，任一失败即整体失败；`PanelAccess::allows_paths` 的实现也应经它裁决。
/// 裁决不保序执行，先完成的立即让出名额，一条慢裁决只占自己那一个；结果按序号写回。
pub async fn authorize_bounded<T, E, F>(checks: impl IntoIterator<Item = F>) -> Result<Vec<T>, E>
where
    F: Future<Output = Result<T, E>>,
{
    // 先落成 Vec：直接把闭包 Map 交给 stream 会让外层 future 的 Send 推导卡在高阶生命周期上。
    let checks: Vec<_> = checks
        .into_iter()
        .enumerate()
        .map(|(index, check)| async move { check.await.map(|decision| (index, decision)) })
        .collect();
    let mut decided: Vec<(usize, T)> = stream::iter(checks)
        .buffer_unordered(AUTHORIZE_CONCURRENCY)
        .try_collect()
        .await?;
    decided.sort_unstable_by_key(|(index, _)| *index);
    Ok(decided.into_iter().map(|(_, decision)| decision).collect())
}

/// 列表单行的终局裁决只收回这一行，旧快照里刚被删掉或转走的行不能拖垮整页；`Failed` 仍让本次检查失败。
pub(crate) fn settle_row<T>(
    decision: Result<T, ResourceError>,
    withheld: T,
) -> Result<T, ResourceError> {
    match decision {
        Err(error) if !error.is_retryable() => Ok(withheld),
        decision => decision,
    }
}

pub(super) async fn authorize<R: ResourceContract>(
    resource: &R,
    viewer: &Viewer,
    id: Option<&R::Id>,
    operation: ResourceOperation,
) -> Result<ResourceAccess, ResourceError> {
    resource.access(viewer, id).await?.require(operation)
}
