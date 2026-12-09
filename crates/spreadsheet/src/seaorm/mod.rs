mod importer;

pub use importer::SeaOrmImporter;

use kxed_plugins::seaorm::sea_orm::{
    ActiveModelTrait, DatabaseTransaction, DbErr, EntityTrait, IntoActiveModel,
};
use kxed_core::audit::Actor;
use kxed_core::{AppCtx, TenantId};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;

/// SeaORM 强类型导入策略。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeaOrmImportStrategy {
    /// 仅插入新行，遇主键或唯一约束冲突报错。
    #[default]
    InsertOnly,
    /// 按业务键存在则更新，不存在则插入。
    Upsert,
    /// 仅更新已存在记录，目标不存在则记为失败行。
    UpdateOnly,
}

/// 透传给 SeaORM 导入执行器的可信租户与审计操作者上下文。
#[derive(Clone, Debug, Default)]
pub struct SeaOrmImportCtx {
    pub tenant: Option<TenantId>,
    pub actor: Option<Actor>,
}

impl SeaOrmImportCtx {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_tenant(mut self, tenant: TenantId) -> Self {
        self.tenant = Some(tenant);
        self
    }

    pub fn with_actor(mut self, actor: Actor) -> Self {
        self.actor = Some(actor);
        self
    }

    /// 从请求上下文提取当前可信租户与操作者。
    pub fn from_app_ctx(ctx: &AppCtx) -> Self {
        let identity = ctx.identity();
        let tenant = identity.as_deref().and_then(TenantId::from_identity);
        let actor = identity
            .as_deref()
            .map(Actor::from_identity)
            .or_else(|| Some(kxed_core::audit::current_actor()));
        Self { tenant, actor }
    }
}

/// [`SeaOrmRowBinder::find_existing`] 返回的装箱异步查重结果类型别名。
pub type SeaOrmFindFuture<'a, M> =
    Pin<Box<dyn Future<Output = Result<Option<M>, DbErr>> + Send + 'a>>;

/// 强类型 SeaORM 行绑定适配器：由业务声明如何插入、按租户与业务键查重以及合并更新。
pub trait SeaOrmRowBinder<E, T>: Send + Sync
where
    E: EntityTrait,
    E::Model: IntoActiveModel<E::ActiveModel>,
    E::ActiveModel: ActiveModelTrait<Entity = E> + Send,
{
    /// 将强类型行转为待插入的 `ActiveModel`（必须使用传入的可信 `tenant`，绝不信任表内伪造租户列）。
    fn build_insert(&self, item: &T, tenant: Option<&TenantId>) -> Result<E::ActiveModel, String>;

    /// 在当前事务内按可信租户与唯一业务键查找已有记录（`Upsert` / `UpdateOnly` 时调用）。
    fn find_existing<'a>(
        &'a self,
        _txn: &'a DatabaseTransaction,
        _item: &'a T,
        _tenant: Option<&'a TenantId>,
    ) -> SeaOrmFindFuture<'a, E::Model> {
        Box::pin(async { Ok(None) })
    }

    /// 将导入行变更合并到既有 `Model` 生成待更新 `ActiveModel`。
    fn build_update(
        &self,
        existing: E::Model,
        _item: &T,
        _tenant: Option<&TenantId>,
    ) -> Result<E::ActiveModel, String> {
        Ok(existing.into_active_model())
    }
}
