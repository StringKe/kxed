//! task 位置的 procedure 的输出：签名串绑定任务号、procedure 名与发起人，`task.status`、`task.cancel` 先验签再查任务，任务号本身不是授权凭据，别的用户拿到签名串也查不到。

use kxed_core::crypto::{AppCtxCrypto, Signer};
use kxed_core::{AppCtx, AppErr, Identity};
use serde::{Deserialize, Serialize};
use std::marker::PhantomData;
use std::time::Duration;
use utoipa::openapi::schema::{ObjectBuilder, Schema, Type};
use utoipa::openapi::RefOr;
use utoipa::{PartialSchema, ToSchema};

const PURPOSE: &str = "kxed.procedure.task";
const TTL: Duration = Duration::from_secs(30 * 24 * 3600);

/// 线上是 `{ "task": "<签名串>" }`；`R` 是任务成功时的结果类型，只用于生成客户端类型。
#[derive(Serialize, Deserialize)]
#[serde(bound = "")]
pub struct TaskRef<R> {
    task: String,
    #[serde(skip)]
    result: PhantomData<fn() -> R>,
}

#[derive(Serialize, Deserialize)]
struct Claims {
    id: String,
    procedure: String,
    guard: String,
    subject: String,
    tenant: Option<String>,
}

impl<R> TaskRef<R> {
    #[doc(hidden)]
    /// 提交之前先取签名密钥：缺 `app.key` 时不留下一个调用方拿不到的任务。
    pub fn signer(ctx: &AppCtx) -> Result<Signer, AppErr> {
        ctx.signer()
    }

    #[doc(hidden)]
    pub fn sign(signer: &Signer, ctx: &AppCtx, id: &str, procedure: &str) -> Result<Self, AppErr> {
        let who = ctx.identity().ok_or_else(AppErr::unauthorized)?;
        let claims = claims(&who, id, procedure);
        let task = signer
            .sign_token(PURPOSE, &claims, TTL)
            .map_err(AppErr::internal)?;
        Ok(Self {
            task,
            result: PhantomData,
        })
    }

    pub fn as_str(&self) -> &str {
        &self.task
    }
}

/// 验签并核对当前调用方的 guard、subject 与 tenant，返回 `(任务号, procedure 名)`；任一不符都是与不存在相同的 404。
#[doc(hidden)]
pub fn verify_task_ref(
    ctx: &AppCtx,
    who: &Identity,
    task: &str,
) -> Result<(String, String), AppErr> {
    let claims: Claims = ctx
        .signer()?
        .verify_token(PURPOSE, task)
        .map_err(|_| AppErr::not_found())?;
    let owner = claims.guard == who.guard().as_str()
        && claims.subject == who.subject()
        && claims.tenant.as_deref() == who.tenant();
    if !owner {
        return Err(AppErr::not_found());
    }
    Ok((claims.id, claims.procedure))
}

fn claims(who: &Identity, id: &str, procedure: &str) -> Claims {
    Claims {
        id: id.to_owned(),
        procedure: procedure.to_owned(),
        guard: who.guard().as_str().to_owned(),
        subject: who.subject().to_owned(),
        tenant: who.tenant().map(ToOwned::to_owned),
    }
}

impl<R> PartialSchema for TaskRef<R> {
    fn schema() -> RefOr<Schema> {
        ObjectBuilder::new()
            .property("task", ObjectBuilder::new().schema_type(Type::String))
            .required("task")
            .into()
    }
}

impl<R> ToSchema for TaskRef<R> {}

impl<R> std::fmt::Debug for TaskRef<R> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TaskRef")
            .field("task", &self.task)
            .finish()
    }
}
