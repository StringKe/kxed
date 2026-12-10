use super::{ResourceContract, ResourceError, ResourceErrorKind};
use crate::sdui::Viewer;
use futures_util::{stream, StreamExt, TryStreamExt};
use kxed_core::auth::{AttrValue, AuthzError, ColumnMapping, EntityUid, FilterPlan};
use std::collections::BTreeMap;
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

/// 将 6 项 [`ResourceOperation`] 映射到 Cedar 动作标识，供 [`ResourceAccess::from_actions`] 直接调用 `kxed_core::auth::Authorizer`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResourceActionMap {
    pub list: Option<String>,
    pub create: Option<String>,
    pub view: Option<String>,
    pub update: Option<String>,
    pub delete: Option<String>,
    pub restore: Option<String>,
}

impl ResourceActionMap {
    /// 按命名空间前缀生成标准 6 动作（`{prefix}::List` / `Create` / `View` / `Update` / `Delete` / `Restore`）。
    pub fn with_prefix(prefix: &str) -> Self {
        let prefix = prefix.trim_end_matches(':');
        Self {
            list: Some(format!("{prefix}::List")),
            create: Some(format!("{prefix}::Create")),
            view: Some(format!("{prefix}::View")),
            update: Some(format!("{prefix}::Update")),
            delete: Some(format!("{prefix}::Delete")),
            restore: Some(format!("{prefix}::Restore")),
        }
    }

    pub fn action_for(&self, operation: ResourceOperation) -> Option<&str> {
        match operation {
            ResourceOperation::List => self.list.as_deref(),
            ResourceOperation::Create => self.create.as_deref(),
            ResourceOperation::View => self.view.as_deref(),
            ResourceOperation::Update => self.update.as_deref(),
            ResourceOperation::Delete => self.delete.as_deref(),
            ResourceOperation::Restore => self.restore.as_deref(),
        }
    }
}

/// 默认无权限，公开资源也必须由授权引擎显式放行。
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

    /// 通过挂载在 `Viewer` 上的 `kxed_core::auth::Authorizer` 按动作映射表逐项判定并投影为 [`ResourceAccess`]。
    /// 未认证或未注册 `Authorizer` 时一律 fail-closed 返回 `ResourceAccess::none()`；引擎不可用返回可重试错误。
    pub async fn from_actions(
        viewer: &Viewer,
        actions: &ResourceActionMap,
        resource: Option<EntityUid>,
        resource_attrs: BTreeMap<String, AttrValue>,
    ) -> Result<Self, ResourceError> {
        let mut access = Self::none();
        let ops = [
            ResourceOperation::List,
            ResourceOperation::Create,
            ResourceOperation::View,
            ResourceOperation::Update,
            ResourceOperation::Delete,
            ResourceOperation::Restore,
        ];
        for op in ops {
            let Some(action) = actions.action_for(op) else {
                continue;
            };
            match viewer
                .inspect_action(action, resource.clone(), resource_attrs.clone())
                .await
            {
                Ok(decision) if decision.is_allowed() => {
                    access = access.allow(op);
                }
                Ok(_)
                | Err(AuthzError::Unauthenticated | AuthzError::AuthorizerNotRegistered) => {}
                Err(error) => return Err(authz_error_to_resource_error(error)),
            }
        }
        Ok(access)
    }

    /// 按动作命名空间前缀直接经 `kxed_core::auth::Authorizer` 判定 6 项操作。
    pub async fn from_authorizer(
        viewer: &Viewer,
        action_prefix: &str,
        resource: Option<EntityUid>,
        resource_attrs: BTreeMap<String, AttrValue>,
    ) -> Result<Self, ResourceError> {
        let map = ResourceActionMap::with_prefix(action_prefix);
        Self::from_actions(viewer, &map, resource, resource_attrs).await
    }
}

/// 通过 `Viewer` 上的 `kxed_core::auth::Authorizer` 生成列表/查询三态 [`FilterPlan`]。
pub async fn plan_list_filter(
    viewer: &Viewer,
    list_action: impl Into<String>,
    resource_type: impl Into<String>,
    column_mappings: Vec<ColumnMapping>,
) -> Result<FilterPlan, ResourceError> {
    match viewer
        .plan_filter(list_action, resource_type, column_mappings)
        .await
    {
        Ok(plan) => Ok(plan),
        Err(AuthzError::Unauthenticated | AuthzError::AuthorizerNotRegistered) => {
            Ok(FilterPlan::DenyAll)
        }
        Err(error) => Err(authz_error_to_resource_error(error)),
    }
}

pub(crate) fn authz_error_to_resource_error(error: AuthzError) -> ResourceError {
    match error {
        AuthzError::Unauthenticated | AuthzError::Forbidden { .. } => {
            ResourceError::builtin(ResourceErrorKind::Denied, "fly-operation-denied")
        }
        other => {
            tracing::warn!(
                target: "kxed::livecell",
                error = %other,
                "Fly resource authorization check failed"
            );
            ResourceError::operation(ResourceErrorKind::Failed)
        }
    }
}

/// 一页记录、动作与 Panel 导航的裁决最多同时在途的数量。裁决通常要查数据库，不设上限时一次翻页或一次输入事件会占满连接池，拖慢同进程其他请求。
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

/// 列表单行的终局裁决只收回这一行，快照里刚被删掉或转走的行不能拖垮整页；`Failed` 仍让本次检查失败。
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
    match operation {
        ResourceOperation::Create if !resource.supports_create() => {
            return Err(ResourceError::builtin(
                ResourceErrorKind::Denied,
                "fly-operation-denied",
            ));
        }
        ResourceOperation::Delete if !resource.supports_delete() => {
            return Err(ResourceError::builtin(
                ResourceErrorKind::Denied,
                "fly-operation-denied",
            ));
        }
        _ => {}
    }
    resource.access(viewer, id).await?.require(operation)
}
