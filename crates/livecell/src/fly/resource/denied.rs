//! 用户提交在执行闸门（授权、表单校验、版本冲突）处被拦下时交宿主与资源留痕。
//! 只在提交的处理入口调用；渲染期判断按钮可见性的 `access` 与 `authorize_action` 不经过这里，否则每次渲染都会写行。

use crate::fly::{ResourceContract, ResourceError, ResourceErrorKind};
use crate::live::{DeniedSubmit, SubmitRejection, SubmitRejectionKind, Viewer, current_procedures};

fn is_version_conflict(error: &ResourceError) -> bool {
    error.kind() == ResourceErrorKind::Conflict
        && error
            .builtin_message()
            .is_some_and(|msg| msg.key() == "fly-error-version-conflict")
}

/// 提交的结果是 `Denied`（闸门拒绝或写方法返回）或版本冲突时留痕，其余错误不记。
pub(crate) async fn report<R: ResourceContract + ?Sized>(
    error: &ResourceError,
    operation: &str,
    ids: impl IntoIterator<Item = String>,
) {
    let ids: Vec<String> = ids.into_iter().collect();
    if error.kind() == ResourceErrorKind::Denied {
        refused::<R>(operation, ids).await;
    } else if is_version_conflict(error) {
        notify_rejection::<R>(operation, SubmitRejectionKind::VersionConflict, ids, []).await;
    }
}

/// 同 [`report`]，额外回调资源自身的 `on_submit_rejected`。
pub(crate) async fn report_on<R: ResourceContract>(
    resource: &R,
    viewer: &Viewer,
    error: &ResourceError,
    operation: &str,
    ids: impl IntoIterator<Item = String>,
) {
    let ids: Vec<String> = ids.into_iter().collect();
    if error.kind() == ResourceErrorKind::Denied {
        refused_on(resource, viewer, operation, ids).await;
    } else if is_version_conflict(error) {
        rejected_on(
            resource,
            viewer,
            operation,
            SubmitRejectionKind::VersionConflict,
            ids,
            [],
        )
        .await;
    }
}

/// 页面自己判定拒绝、没有构造 `ResourceError` 的提交走这里。
pub(crate) async fn refused<R: ResourceContract + ?Sized>(
    operation: &str,
    ids: impl IntoIterator<Item = String>,
) {
    let ids: Vec<String> = ids.into_iter().collect();
    // 回调与 `within_procedures` 之外没有本页身份可记，宿主也就无从写入。
    if let Some(page) = current_procedures() {
        page.denied(DeniedSubmit::new(R::label(), operation, ids.clone()))
            .await;
        page.submit_rejected(SubmitRejection::new(
            R::label(),
            operation,
            SubmitRejectionKind::Denied,
            ids,
        ))
        .await;
    }
}

/// 同 [`refused`]，额外回调资源自身的 `on_submit_rejected`。
pub(crate) async fn refused_on<R: ResourceContract>(
    resource: &R,
    viewer: &Viewer,
    operation: &str,
    ids: impl IntoIterator<Item = String>,
) {
    let ids: Vec<String> = ids.into_iter().collect();
    let rejection = SubmitRejection::new(
        R::label(),
        operation,
        SubmitRejectionKind::Denied,
        ids.clone(),
    );
    resource.on_submit_rejected(viewer, &rejection).await;
    if let Some(page) = current_procedures() {
        page.denied(DeniedSubmit::new(R::label(), operation, ids))
            .await;
        page.submit_rejected(rejection).await;
    }
}

/// 非权限原因的闸门拦截（表单声明式校验、编辑页要求重载版本冲突）走这里，触发资源与宿主拒绝钩子。
pub(crate) async fn rejected_on<R: ResourceContract>(
    resource: &R,
    viewer: &Viewer,
    operation: &str,
    kind: SubmitRejectionKind,
    ids: impl IntoIterator<Item = String>,
    fields: impl IntoIterator<Item = String>,
) {
    let rejection = SubmitRejection::new(R::label(), operation, kind, ids).with_fields(fields);
    resource.on_submit_rejected(viewer, &rejection).await;
    if let Some(page) = current_procedures() {
        page.submit_rejected(rejection).await;
    }
}

async fn notify_rejection<R: ResourceContract + ?Sized>(
    operation: &str,
    kind: SubmitRejectionKind,
    ids: impl IntoIterator<Item = String>,
    fields: impl IntoIterator<Item = String>,
) {
    if let Some(page) = current_procedures() {
        page.submit_rejected(
            SubmitRejection::new(R::label(), operation, kind, ids).with_fields(fields),
        )
        .await;
    }
}
