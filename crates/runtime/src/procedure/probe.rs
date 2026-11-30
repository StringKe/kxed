//! 不执行函数体的两种预判，给界面用：`admit_many` 只走身份、暴露、role 与 permission、记录绑定与 `can`，结果是每行一个布尔值；`validate` 只走身份、暴露、授权与 input 校验。两者都不扣限流、不写审计，调用时服务端照样走完整流水线。

use super::auth::gate::admit_with;
use super::registry::{find_raw, is_plugin_builtin, plugin_builtins_active};
use super::zero::fill_missing;
use super::{authorize_bound, Caller, Checks, ProcedureBind, RpcState};
use futures_util::future::BoxFuture;
use futures_util::{stream, StreamExt, TryStreamExt};
use kxed_core::{AppCtx, AppErr, StatusCode};
use serde_json::Value;
use std::sync::Arc;

/// 宏为每个 procedure 生成：`keys` 是每行的 `id`，返回同序的放行结果；没有 `Found` 的 procedure 只看 role 与 permission。
pub type JsonAdmit =
    for<'a> fn(&'a AppCtx, Vec<Value>, Checks) -> BoxFuture<'a, Result<Vec<bool>, AppErr>>;

/// 宏为每个 procedure 生成：把 JSON 解码成 input 并跑 garde 规则，不验上传令牌。
pub type JsonValidate = fn(Value) -> Result<(), AppErr>;

/// 同一行的判定并发上限，与 Fly 逐行授权一致。
const ROW_CONCURRENCY: usize = 8;

fn resolve_registration(
    ctx: &AppCtx,
    name: &str,
) -> Result<&'static super::ProcedureRegistration, AppErr> {
    let plugin_builtins = ctx
        .state::<Arc<RpcState>>()
        .map_or_else(plugin_builtins_active, |state| state.plugin_builtins());
    find_raw(name)
        .filter(|registration| plugin_builtins || !is_plugin_builtin(registration.descriptor.name))
        .ok_or_else(AppErr::not_found)
}

/// `keys` 为空时判一次、返回一个结果。调用方未登录或缺 role、permission 时整页为 false；认证或授权来源不可用时返回错误，界面不能把它当成拒绝。
pub async fn admit_many(
    ctx: &AppCtx,
    caller: Caller,
    name: &str,
    keys: Vec<Value>,
) -> Result<Vec<bool>, AppErr> {
    let registration = resolve_registration(ctx, name)?;
    let rows = keys.len().max(1);
    let admitted = match admit_with(ctx, &caller, registration.descriptor, false).await {
        Ok(admitted) => admitted,
        Err(error) if refused(&error) => return Ok(vec![false; rows]),
        Err(error) => return Err(error),
    };
    if keys.is_empty() {
        return Ok(vec![true]);
    }
    (registration.admit)(&admitted.scope, keys, admitted.checks).await
}

/// 校验失败返回 422 与 `violations`；未授权的调用方拿不到字段错误，先得到 401 或 403。
/// 没填的必填字段按类型补零值再校验，所以结果里可能带这些字段的违例，调用方只取自己关心的字段。
pub async fn validate(
    ctx: &AppCtx,
    caller: Caller,
    name: &str,
    input: Value,
) -> Result<(), AppErr> {
    let registration = resolve_registration(ctx, name)?;
    admit_with(ctx, &caller, registration.descriptor, false).await?;
    let input = fill_missing(&(registration.descriptor.input)(), input);
    (registration.validate)(input)
}

fn refused(error: &AppErr) -> bool {
    matches!(
        error.status(),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
    )
}

#[doc(hidden)]
pub fn admit_unbound(
    _ctx: &AppCtx,
    keys: Vec<Value>,
    _checks: Checks,
) -> BoxFuture<'_, Result<Vec<bool>, AppErr>> {
    Box::pin(async move { Ok(vec![true; keys.len()]) })
}

/// 一次 [`ProcedureBind::bind_many`] 取回整页，再逐行判 `can`；取不到的行、解不开的 key 与被拒的行只收回该行。
#[doc(hidden)]
pub fn admit_bound<'a, B: ProcedureBind>(
    ctx: &'a AppCtx,
    keys: Vec<Value>,
    can: &'static [&'static [&'static str]],
    checks: Checks,
) -> BoxFuture<'a, Result<Vec<bool>, AppErr>> {
    Box::pin(async move {
        let mut decoded = Vec::with_capacity(keys.len());
        let mut wanted = Vec::new();
        for key in keys {
            match serde_json::from_value::<B::Key>(key) {
                Ok(key) => {
                    decoded.push(true);
                    wanted.push(key);
                }
                Err(_) => decoded.push(false),
            }
        }
        let mut found = B::bind_many(ctx, wanted).await?.into_iter();
        let rows: Vec<Option<B>> = decoded
            .into_iter()
            .map(|ok| if ok { found.next().flatten() } else { None })
            .collect();
        stream::iter(rows)
            .map(|row| async move {
                let Some(row) = row else { return Ok(false) };
                if !checks.policy {
                    return Ok(true);
                }
                match authorize_bound(ctx, can, row.resource()).await {
                    Ok(()) => Ok(true),
                    Err(error) if refused(&error) => Ok(false),
                    Err(error) => Err(error),
                }
            })
            .buffered(ROW_CONCURRENCY)
            .try_collect()
            .await
    })
}

#[doc(hidden)]
pub fn json_validate<P: super::Procedure>(input: Value) -> Result<(), AppErr> {
    let input: P::Input = super::execute::decode(input)?;
    kxed_core::__private::input_violations(&input)
}
