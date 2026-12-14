//! 用户提交被拒时交宿主留痕。只在提交的处理入口调用；渲染期判断按钮可见性的 `access` 与 `authorize_action` 不经过这里，否则每次渲染都会写行。

use crate::fly::{ResourceContract, ResourceError, ResourceErrorKind};
use crate::live::{current_procedures, DeniedSubmit};

/// 提交的结果是 `Denied`（闸门拒绝或写方法返回）时留痕，其余错误不记。
pub(crate) async fn report<R: ResourceContract + ?Sized>(
    error: &ResourceError,
    operation: &str,
    ids: impl IntoIterator<Item = String>,
) {
    if error.kind() == ResourceErrorKind::Denied {
        refused::<R>(operation, ids).await;
    }
}

/// 页面自己判定拒绝、没有构造 `ResourceError` 的提交走这里。
pub(crate) async fn refused<R: ResourceContract + ?Sized>(
    operation: &str,
    ids: impl IntoIterator<Item = String>,
) {
    // 回调与 `within_procedures` 之外没有本页身份可记，宿主也就无从写入。
    if let Some(page) = current_procedures() {
        page.denied(DeniedSubmit::new(R::label(), operation, ids))
            .await;
    }
}
