//! 统一动作执行后端抽象：将泛型 `OperationAction<I>` 类型擦除为可放入 `ResourceAction` / `ActionState` / `PageActions` / `FlyTable` 的单轨执行源。

use crate::fly::resource::{OperationPreview, ResourceError};
use crate::sdui::{ComponentFuture, Viewer};
use serde_json::Value;
use std::sync::Arc;

/// 类型擦除后的动作目标，ID 均为已通过页面可信快照校验的规范字符串。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RawActionTarget {
    Page,
    Record(String),
    Bulk(Vec<String>),
}

/// 传给 `ActionBackend` 的单次预览或执行请求。
#[derive(Clone, Debug)]
pub(crate) struct RawOperationRequest {
    pub viewer: Viewer,
    pub target: RawActionTarget,
    pub data: Value,
    pub idempotency_key: Option<String>,
    pub confirm_token: Option<String>,
}

/// 动作唯一执行源：内联 `OperationAction`、绑定 `Procedure` 或回落到宿主 `ResourceContract`/`PageContract`。
#[derive(Clone, Default)]
pub(crate) enum ActionDispatch {
    Operation(Arc<dyn ActionBackend>),
    Procedure(&'static str),
    #[default]
    HostContract,
}

impl ActionDispatch {
    pub(crate) const fn bound_procedure(&self) -> Option<&'static str> {
        match self {
            Self::Procedure(name) => Some(*name),
            Self::Operation(_) | Self::HostContract => None,
        }
    }

    pub(crate) fn backend(&self) -> Option<&Arc<dyn ActionBackend>> {
        match self {
            Self::Operation(backend) => Some(backend),
            Self::Procedure(_) | Self::HostContract => None,
        }
    }
}

/// 由 `OperationAction<I>` 实现的类型擦除执行契约。
pub(crate) trait ActionBackend: Send + Sync {
    fn has_preview(&self) -> bool;
    fn has_audit(&self) -> bool;

    fn authorize<'a>(
        &'a self,
        viewer: &'a Viewer,
        target: &'a RawActionTarget,
    ) -> ComponentFuture<'a, Result<bool, ResourceError>>;

    fn authorize_submission<'a>(
        &'a self,
        request: &'a RawOperationRequest,
    ) -> ComponentFuture<'a, Result<bool, ResourceError>>;

    fn preview<'a>(
        &'a self,
        request: &'a RawOperationRequest,
    ) -> ComponentFuture<'a, Result<Option<OperationPreview>, ResourceError>>;

    fn execute<'a>(
        &'a self,
        request: &'a RawOperationRequest,
    ) -> ComponentFuture<'a, Result<(), ResourceError>>;
}

/// 行内编辑列直接绑定自包含 `OperationAction` 时的统一鉴权与执行入口。
pub(crate) async fn run_inline_backend(
    backend: &Arc<dyn ActionBackend>,
    viewer: &Viewer,
    record_id: String,
    patch: &Value,
) -> Result<(), ResourceError> {
    let req = RawOperationRequest {
        viewer: viewer.clone(),
        target: RawActionTarget::Record(record_id),
        data: patch.clone(),
        idempotency_key: None,
        confirm_token: None,
    };
    if !backend.authorize_submission(&req).await? {
        return Err(ResourceError::builtin(
            crate::fly::ResourceErrorKind::Denied,
            "fly-action-denied",
        ));
    }
    backend.execute(&req).await
}

pub(super) fn collect_operation_checks<'a>(
    action: &'a super::ResourceAction,
    records: &'a std::collections::BTreeSet<String>,
    bulk: bool,
    out: &mut Vec<(
        &'a super::ResourceAction,
        Option<&'a String>,
        RawActionTarget,
    )>,
) {
    match action.scope {
        super::ActionScope::Page => out.push((action, None, RawActionTarget::Page)),
        super::ActionScope::Record => {
            for key in records {
                out.push((action, Some(key), RawActionTarget::Record(key.clone())));
            }
        }
        super::ActionScope::Bulk if bulk => {
            for key in records {
                out.push((action, Some(key), RawActionTarget::Bulk(vec![key.clone()])));
            }
        }
        super::ActionScope::Bulk => {}
    }
}
