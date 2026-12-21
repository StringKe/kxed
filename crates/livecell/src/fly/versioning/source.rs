//! 版本历史数据源 trait 与细粒度动作权限矩阵：`VersionActionPermission` 同时驱动按钮裁剪与服务端二次校验。

use super::contract::{
    PublishRequest, RollbackOutcome, RollbackRequest, VersionDiffPayload, VersionId, VersionPage,
    VersionSnapshot, VersionSummary,
};
use crate::fly::{ResourceError, ResourceErrorKind};
use crate::sdui::{ComponentFuture, Viewer};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// 面向当前查看者与目标资源的版本操作权限矩阵（可由 Cedar Policy 或角色推导）。
/// 同时控制前端按钮裁剪与服务端二次校验。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionActionPermission {
    pub view: bool,
    pub compare: bool,
    pub rollback: bool,
    pub publish: bool,
}

impl VersionActionPermission {
    pub const fn all() -> Self {
        Self {
            view: true,
            compare: true,
            rollback: true,
            publish: true,
        }
    }

    pub const fn read_only() -> Self {
        Self {
            view: true,
            compare: true,
            rollback: false,
            publish: false,
        }
    }

    pub const fn none() -> Self {
        Self {
            view: false,
            compare: false,
            rollback: false,
            publish: false,
        }
    }

    pub const fn with_view(mut self, allow: bool) -> Self {
        self.view = allow;
        self
    }

    pub const fn with_compare(mut self, allow: bool) -> Self {
        self.compare = allow;
        self
    }

    pub const fn with_rollback(mut self, allow: bool) -> Self {
        self.rollback = allow;
        self
    }

    pub const fn with_publish(mut self, allow: bool) -> Self {
        self.publish = allow;
        self
    }

    pub const fn can_view(self) -> bool {
        self.view
    }

    pub const fn can_compare(self) -> bool {
        self.compare
    }

    pub const fn can_rollback(self) -> bool {
        self.rollback
    }

    pub const fn can_publish(self) -> bool {
        self.publish
    }
}

/// 资源级版本历史数据源契约。所有方法都接收可信 `Viewer` 与目标 `resource_id`，须在实现侧再次核验租户与权限。
pub trait VersionHistorySource: Send + Sync + 'static {
    /// 计算当前查看者对目标资源版本管理的细粒度权限。
    fn permissions<'a>(
        &'a self,
        viewer: &'a Viewer,
        resource_id: &'a str,
    ) -> ComponentFuture<'a, Result<VersionActionPermission, ResourceError>>;

    /// 分页列出目标资源的版本摘要（新的在前）。
    fn list_versions<'a>(
        &'a self,
        viewer: &'a Viewer,
        resource_id: &'a str,
        cursor: Option<&'a str>,
        limit: usize,
    ) -> ComponentFuture<'a, Result<VersionPage, ResourceError>>;

    /// 获取单个版本的只读快照。
    fn snapshot<'a>(
        &'a self,
        viewer: &'a Viewer,
        resource_id: &'a str,
        version_id: &'a VersionId,
    ) -> ComponentFuture<'a, Result<VersionSnapshot, ResourceError>>;

    /// 计算 `base` 到 `target` 的结构化字段与文本行级差异。
    fn diff<'a>(
        &'a self,
        viewer: &'a Viewer,
        resource_id: &'a str,
        base: &'a VersionId,
        target: &'a VersionId,
    ) -> ComponentFuture<'a, Result<VersionDiffPayload, ResourceError>>;

    /// 将目标资源回滚至 `request.target_version`（默认拒绝，只读源无需覆写）。
    fn rollback<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _resource_id: &'a str,
        _request: RollbackRequest,
    ) -> ComponentFuture<'a, Result<RollbackOutcome, ResourceError>> {
        Box::pin(async { Err(ResourceError::operation(ResourceErrorKind::Denied)) })
    }

    /// 将目标版本发布/切换为当前生效版本（默认拒绝，只读源无需覆写）。
    fn publish<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _resource_id: &'a str,
        _request: PublishRequest,
    ) -> ComponentFuture<'a, Result<VersionSummary, ResourceError>> {
        Box::pin(async { Err(ResourceError::operation(ResourceErrorKind::Denied)) })
    }
}

impl<S: VersionHistorySource> VersionHistorySource for Arc<S> {
    fn permissions<'a>(
        &'a self,
        viewer: &'a Viewer,
        resource_id: &'a str,
    ) -> ComponentFuture<'a, Result<VersionActionPermission, ResourceError>> {
        (**self).permissions(viewer, resource_id)
    }

    fn list_versions<'a>(
        &'a self,
        viewer: &'a Viewer,
        resource_id: &'a str,
        cursor: Option<&'a str>,
        limit: usize,
    ) -> ComponentFuture<'a, Result<VersionPage, ResourceError>> {
        (**self).list_versions(viewer, resource_id, cursor, limit)
    }

    fn snapshot<'a>(
        &'a self,
        viewer: &'a Viewer,
        resource_id: &'a str,
        version_id: &'a VersionId,
    ) -> ComponentFuture<'a, Result<VersionSnapshot, ResourceError>> {
        (**self).snapshot(viewer, resource_id, version_id)
    }

    fn diff<'a>(
        &'a self,
        viewer: &'a Viewer,
        resource_id: &'a str,
        base: &'a VersionId,
        target: &'a VersionId,
    ) -> ComponentFuture<'a, Result<VersionDiffPayload, ResourceError>> {
        (**self).diff(viewer, resource_id, base, target)
    }

    fn rollback<'a>(
        &'a self,
        viewer: &'a Viewer,
        resource_id: &'a str,
        request: RollbackRequest,
    ) -> ComponentFuture<'a, Result<RollbackOutcome, ResourceError>> {
        (**self).rollback(viewer, resource_id, request)
    }

    fn publish<'a>(
        &'a self,
        viewer: &'a Viewer,
        resource_id: &'a str,
        request: PublishRequest,
    ) -> ComponentFuture<'a, Result<VersionSummary, ResourceError>> {
        (**self).publish(viewer, resource_id, request)
    }
}
