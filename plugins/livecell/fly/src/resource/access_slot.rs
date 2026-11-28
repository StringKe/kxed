//! Resource 的放行：槽位给了 `access` 就调它拿操作清单，否则按各操作槽位的 `admit` 派生。

use super::procedures::{call, malformed, page, ResourceProcedures};
use super::{
    ResourceAccess, ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation,
};
use kxed_livecell_sdui::current_procedures;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::future::Future;

/// 操作名与 `ResourceOperation` 一一对应，顺序无关；未知名字是实现错误，不静默忽略。
pub(crate) async fn declared<R: ResourceContract + ?Sized>(
    name: &'static str,
    id: Option<String>,
) -> Result<ResourceAccess, ResourceError> {
    let output = call(name, json!({ "id": id })).await?;
    let names: Vec<String> =
        serde_json::from_value(output).map_err(|_| malformed::<R>("access"))?;
    names
        .into_iter()
        .try_fold(ResourceAccess::none(), |access, name| {
            let operation = operation(&name).ok_or_else(|| malformed::<R>("access"))?;
            Ok(access.allow(operation))
        })
}

fn operation(name: &str) -> Option<ResourceOperation> {
    Some(match name {
        "list" => ResourceOperation::List,
        "create" => ResourceOperation::Create,
        "view" => ResourceOperation::View,
        "update" => ResourceOperation::Update,
        "delete" => ResourceOperation::Delete,
        "restore" => ResourceOperation::Restore,
        _ => return None,
    })
}

/// 从槽位派生的放行：列表级判 `list`、`create` 与回收站，记录级判 `find`、`update`、`delete` 与 `restore`。
pub(crate) async fn access<R: ResourceContract + ?Sized>(
    slots: ResourceProcedures,
    id: Option<String>,
) -> Result<ResourceAccess, ResourceError> {
    if let Some(name) = slots.access {
        return declared::<R>(name, id).await;
    }
    let owned = page()?;
    let procedures = owned.procedures();
    let checks: &[(Option<&'static str>, ResourceOperation)] = match id {
        None => &[
            (slots.list, ResourceOperation::List),
            (slots.create, ResourceOperation::Create),
            (slots.list_deleted, ResourceOperation::Restore),
        ],
        Some(_) => &[
            (slots.find, ResourceOperation::View),
            (slots.update, ResourceOperation::Update),
            (slots.delete, ResourceOperation::Delete),
            (slots.restore, ResourceOperation::Restore),
        ],
    };
    let mut access = ResourceAccess::none();
    for (name, operation) in checks {
        let Some(name) = *name else { continue };
        let bound = procedures.describe(name).is_some_and(|info| info.bound);
        let key = id.as_deref().filter(|_| bound);
        let allowed = match prefetched(name, key) {
            Some(allowed) => allowed,
            None => admitted(&procedures, name, key).await?,
        };
        if allowed {
            access = access.allow(*operation);
        }
    }
    concealed(&procedures, slots, id.is_some(), access).await
}

async fn admitted(
    procedures: &kxed_livecell_sdui::Procedures<'_>,
    name: &'static str,
    id: Option<&str>,
) -> Result<bool, ResourceError> {
    match id {
        Some(id) => Ok(procedures
            .admit_many(name, vec![Value::String(id.to_owned())])
            .await?
            .first()
            .copied()
            .unwrap_or(false)),
        None => Ok(procedures.admit(name).await?),
    }
}

/// 调用方能用 `find`，这一行却没有放行 `View`：与 procedure 流水线一致，它对调用方不可见，按「不存在」处理而不是无权，不泄露这一行是否存在。
async fn concealed(
    procedures: &kxed_livecell_sdui::Procedures<'_>,
    slots: ResourceProcedures,
    record: bool,
    access: ResourceAccess,
) -> Result<ResourceAccess, ResourceError> {
    let Some(find) = slots.find.filter(|_| record) else {
        return Ok(access);
    };
    if access.allows(ResourceOperation::View) {
        return Ok(access);
    }
    let usable = match prefetched_whole(find) {
        Some(usable) => usable,
        None => procedures.admit(find).await?,
    };
    if !usable {
        return Ok(access);
    }
    Err(ResourceError::operation(ResourceErrorKind::NotFound))
}

type Key = (&'static str, Option<String>);

/// 一页记录的放行结果，由 [`prefetch`] 一次取回；[`with_prefetch`] 作用域内的 [`access`] 先查它，查不到再逐条判。
#[derive(Default)]
pub(crate) struct Prefetched {
    rows: HashMap<Key, bool>,
    whole: HashMap<&'static str, bool>,
}

tokio::task_local! {
    static PREFETCHED: Prefetched;
}

/// 没有记录时的整体判定，`concealed` 用它区分「这一行不可见」与「整体无权」。
fn prefetched_whole(name: &'static str) -> Option<bool> {
    PREFETCHED
        .try_with(|page| page.whole.get(name).copied())
        .ok()
        .flatten()
}

fn prefetched(name: &'static str, id: Option<&str>) -> Option<bool> {
    PREFETCHED
        .try_with(|page| page.rows.get(&(name, id.map(str::to_owned))).copied())
        .ok()
        .flatten()
}

/// 一页行的记录级放行：每个槽位对整页 key 只调一次 `admit_many`，没有记录绑定的槽位只判一次；不在 Livecell 回调里时返回空结果。
pub(crate) async fn prefetch<R: ResourceContract + ?Sized>(
    ids: Vec<String>,
) -> Result<Prefetched, ResourceError> {
    let (Some(slots), Some(owned)) = (R::procedures(), current_procedures()) else {
        return Ok(Prefetched::default());
    };
    let procedures = owned.procedures();
    let names: BTreeSet<&'static str> = [slots.find, slots.update, slots.delete, slots.restore]
        .into_iter()
        .flatten()
        .collect();
    let mut decided = HashMap::new();
    let mut whole = HashMap::new();
    if let Some(find) = slots.find {
        whole.insert(find, procedures.admit(find).await?);
    }
    for name in names {
        if procedures.describe(name).is_some_and(|info| info.bound) {
            let keys = ids.iter().cloned().map(Value::String).collect();
            let allowed = procedures.admit_many(name, keys).await?;
            for (id, allowed) in ids.iter().zip(allowed) {
                decided.insert((name, Some(id.clone())), allowed);
            }
        } else {
            decided.insert((name, None), procedures.admit(name).await?);
        }
    }
    Ok(Prefetched {
        rows: decided,
        whole,
    })
}

pub(crate) async fn with_prefetch<T>(page: Prefetched, work: impl Future<Output = T>) -> T {
    PREFETCHED.scope(page, work).await
}
