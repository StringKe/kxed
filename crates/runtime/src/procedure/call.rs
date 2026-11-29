use super::{execute, Caller, Procedure};
use futures_util::future::BoxFuture;
use kxed_core::{AppCtx, AppErr, TaskIdentity, TenantId};

/// 进程内调用 procedure 与系统身份调用 `internal` procedure 的扩展入口，实现给 `AppCtx` 与持有它的上下文类型。
pub trait AppCtxProcedures {
    /// 进程内调用任一 procedure：沿用本 ctx 的调用方身份，对方的 permission、`can` 与校验照常执行，不扣限流。
    fn call<P: Procedure>(
        &self,
        procedure: P,
        input: P::Input,
    ) -> BoxFuture<'_, Result<P::Output, AppErr>>;

    /// Task、Cron、Event 里以系统身份调用 `internal` procedure 的唯一入口。
    fn system(&self) -> SystemCall<'_>;

    /// 当前 procedure 调用是否处于 `dry_run` 演练预览模式。
    fn is_dry_run(&self) -> bool;

    /// 当前 procedure 调用透传的乐观锁期望版本号（若调用方提供）。
    fn expected_version(&self) -> Option<i64>;
}

impl<C: AsRef<AppCtx> + Sync + ?Sized> AppCtxProcedures for C {
    fn call<P: Procedure>(
        &self,
        _procedure: P,
        input: P::Input,
    ) -> BoxFuture<'_, Result<P::Output, AppErr>> {
        Box::pin(execute::<P>(self.as_ref(), Caller::in_process(), input))
    }

    fn system(&self) -> SystemCall<'_> {
        SystemCall {
            ctx: self.as_ref(),
            tenant: None,
            on_behalf_of: None,
        }
    }

    fn is_dry_run(&self) -> bool {
        super::governance::is_dry_run()
    }

    fn expected_version(&self) -> Option<i64> {
        super::governance::expected_version()
    }
}

/// 系统身份的调用：跳过 role、permission 与 `can`，仍执行校验与记录绑定；只接受 `internal` procedure。
pub struct SystemCall<'a> {
    ctx: &'a AppCtx,
    tenant: Option<TenantId>,
    on_behalf_of: Option<TaskIdentity>,
}

impl SystemCall<'_> {
    /// 绑定 `#[tenant]` 实体时要给租户；没给而需要租户时 403 `tenant_required`，不取全部租户。
    pub fn for_tenant(mut self, tenant: TenantId) -> Self {
        self.tenant = Some(tenant);
        self
    }

    /// 代用户执行：对方的 role、permission 与 `can` 按 `who` 重新判定，审计操作者是真实用户。
    pub fn on_behalf_of(mut self, who: &TaskIdentity) -> Self {
        self.on_behalf_of = Some(who.clone());
        self
    }

    pub async fn call<P: Procedure>(
        self,
        _procedure: P,
        input: P::Input,
    ) -> Result<P::Output, AppErr> {
        let caller = Caller::system(self.tenant, self.on_behalf_of);
        execute::<P>(self.ctx, caller, input).await
    }
}
