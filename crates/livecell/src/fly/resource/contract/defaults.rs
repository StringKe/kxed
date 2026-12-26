use super::super::action_slot;
use super::super::procedures::{self as slots, not_implemented, slot_write};
use super::ResourceContract;
use crate::fly::resource::{ResourceAccess, ResourceError};
use crate::sdui::Viewer;
use crate::sdui::table::SharedRecordSource;
use serde_json::Value;
use std::future::Future;

/// 资源表单、服务端校验与提交面转换的触发场景。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormScope {
    Create,
    Edit,
    InlineEdit,
    Import,
}

/// `ResourceContract` 异步方法的返回约束：可跨线程、产出 `Result<T, ResourceError>` 的 future，实现方照常写 `async fn`。
pub trait ResourceReply<T>: Future<Output = Result<T, ResourceError>> + Send {}
impl<T, F: Future<Output = Result<T, ResourceError>> + Send> ResourceReply<T> for F {}

pub(super) async fn access<R: ResourceContract + ?Sized>(
    id: Option<String>,
) -> Result<ResourceAccess, ResourceError> {
    match R::procedures() {
        Some(procedures) => slots::access::<R>(procedures, id).await,
        None => Err(not_implemented(&R::label(), "access", None)),
    }
}

pub(super) async fn authorize_batch<R: ResourceContract + ?Sized>(
    resource: &R,
    viewer: &Viewer,
    ids: &[R::Id],
) -> Result<Vec<ResourceAccess>, ResourceError> {
    use crate::fly::resource::access::{authorize_bounded, settle_row};
    use futures_util::FutureExt;

    authorize_bounded(ids.iter().map(|id| {
        resource
            .access(viewer, Some(id))
            .map(|decision| settle_row(decision, ResourceAccess::none()))
    }))
    .await
}

pub(super) fn records<R: ResourceContract + ?Sized>() -> SharedRecordSource {
    match R::procedures().and_then(|procedures| procedures.list) {
        Some(name) => slots::records::<R>(name, false),
        None => SharedRecordSource::new(slots::Unimplemented(R::label())),
    }
}

pub(super) async fn find<R: ResourceContract + ?Sized>(
    input: Value,
) -> Result<R::Record, ResourceError> {
    let Some(name) = R::procedures().and_then(|procedures| procedures.find) else {
        return Err(not_implemented(&R::label(), "find", None));
    };
    slots::decode::<R, _>(slots::call(name, input).await?, "find")
}

pub(super) async fn create<R: ResourceContract + ?Sized>(
    input: Value,
) -> Result<R::Id, ResourceError> {
    let Some(name) = R::procedures().and_then(|procedures| procedures.create) else {
        return Err(not_implemented(&R::label(), "create", None));
    };
    slots::created_id::<R>(&slots::call(name, input).await?)
}

pub(super) async fn inline_edit<R: ResourceContract + ?Sized>(
    resource: &R,
    viewer: &Viewer,
    id: &R::Id,
    data: &Value,
) -> Result<(), ResourceError> {
    if let Some(name) = R::procedures().and_then(|procedures| procedures.patch) {
        let input = slots::with_id(data, id);
        return slots::call(name, input).await.map(drop);
    }
    resource.update(viewer, id, data).await
}

pub(super) async fn reorder<R: ResourceContract + ?Sized>(
    ids: &[R::Id],
) -> Result<(), ResourceError> {
    let input = serde_json::json!({
        "ids": ids.iter().map(ToString::to_string).collect::<Vec<_>>(),
    });
    slot_write::<R>(|procedures| procedures.reorder, "reorder", input).await
}

pub(super) async fn authorize_action<R: ResourceContract + ?Sized>(
    id: Option<String>,
) -> Result<bool, ResourceError> {
    match R::procedures().and_then(|procedures| procedures.actions) {
        Some(name) => action_slot::allowed(name, id).await,
        None => Ok(false),
    }
}

pub(super) async fn run_action<R: ResourceContract + ?Sized>(
    action: String,
    id: Option<String>,
    ids: Option<Vec<String>>,
    data: Value,
) -> Result<(), ResourceError> {
    match R::procedures().and_then(|procedures| procedures.actions) {
        Some(name) => action_slot::run(name, action, id, ids, data).await,
        None => Err(not_implemented(&R::label(), "run_action", Some(&action))),
    }
}
