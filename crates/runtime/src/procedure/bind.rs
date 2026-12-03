use kxed_core::access::Decision;
use kxed_core::{AppCtx, AppErr, StatusCode};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::future::Future;

/// 按 input 的 `id` 取出记录的参数类型，seaorm 的 `Found<E>` 实现它；`Resource` 是 Policy 判定的资源类型。
/// 绑定不做授权，`can` 由 [`authorize_bound`] 在取出记录之后判。
#[diagnostic::on_unimplemented(
    message = "`{Self}` 未实现 `ProcedureBind`，无法作为 procedure 的绑定资源参数",
    label = "使用 `Found<Entity>` 或为该类型实现 `ProcedureBind`",
    note = "带 `#[bind]` 的参数会按输入 `id` 加载记录后再执行 `can` 权限判定"
)]
pub trait ProcedureBind: Sized + Send + 'static {
    type Key: Serialize + DeserializeOwned + utoipa::PartialSchema + Send + Sync + 'static;
    type Resource: Send + Sync + 'static;

    fn bind(ctx: &AppCtx, key: Self::Key)
        -> impl Future<Output = Result<Self, AppErr>> + Send + '_;

    fn resource(&self) -> &Self::Resource;

    /// 一页记录的绑定，结果与 `keys` 同序，取不到的是 `None`。缺省逐条 [`bind`](Self::bind)；能一次 `WHERE id IN (..)` 取回的实现覆写它，权限投影一页只读一次存储。
    fn bind_many(
        ctx: &AppCtx,
        keys: Vec<Self::Key>,
    ) -> impl Future<Output = Result<Vec<Option<Self>>, AppErr>> + Send + '_ {
        async move {
            let mut rows = Vec::with_capacity(keys.len());
            for key in keys {
                match Self::bind(ctx, key).await {
                    Ok(row) => rows.push(Some(row)),
                    Err(error) if error.status() == StatusCode::NOT_FOUND => rows.push(None),
                    Err(error) => return Err(error),
                }
            }
            Ok(rows)
        }
    }
}

/// `can` 的判定：每组任一动作放行，组与组都要满足。Policy 对动作判 `NotFound` 且该组没有放行时直接 404；被 `Deny` 时再判同一记录的 `view`：`view` 也不通过就返回与记录不存在逐字节相同的 404，调用方不能凭状态码枚举 id。
#[doc(hidden)]
pub async fn authorize_bound<R>(
    ctx: &AppCtx,
    groups: &[&[&str]],
    resource: &R,
) -> Result<(), AppErr>
where
    R: Send + Sync + 'static,
{
    for group in groups {
        match judge_group(ctx, group, resource).await? {
            Verdict::Allowed => {}
            Verdict::Hidden => return Err(AppErr::not_found()),
            Verdict::Refused => return Err(conceal(ctx, resource).await),
        }
    }
    Ok(())
}

enum Verdict {
    Allowed,
    Refused,
    Hidden,
}

async fn judge_group<R>(ctx: &AppCtx, actions: &[&str], resource: &R) -> Result<Verdict, AppErr>
where
    R: Send + Sync + 'static,
{
    let mut hidden = false;
    for action in actions {
        match ctx.inspect(action, resource).await? {
            Decision::Allow => return Ok(Verdict::Allowed),
            Decision::Unavailable => return Err(AppErr::authorization_unavailable()),
            Decision::NotFound => hidden = true,
            Decision::Deny => {}
        }
    }
    Ok(if hidden {
        Verdict::Hidden
    } else {
        Verdict::Refused
    })
}

async fn conceal<R>(ctx: &AppCtx, resource: &R) -> AppErr
where
    R: Send + Sync + 'static,
{
    match ctx.inspect("view", resource).await {
        Ok(Decision::Allow) => AppErr::forbidden(),
        Ok(Decision::Unavailable) => AppErr::authorization_unavailable(),
        Ok(Decision::Deny | Decision::NotFound) => AppErr::not_found(),
        Err(error) => error,
    }
}
