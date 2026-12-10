use kxed_core::auth::{AccessResource, ActionSet, AttrValue, AuthzError, AuthzRequest, EntityUid};
use kxed_core::{AppCtx, AppErr, StatusCode};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::any::{Any, TypeId};
use std::collections::{BTreeMap, HashMap};
use std::future::Future;

type ExtractedResource = (EntityUid, BTreeMap<String, AttrValue>);
type ExtractFn = fn(&dyn Any) -> Result<ExtractedResource, AuthzError>;

/// 将 `ProcedureBind::Resource` 映射到 `kxed_core::auth::AccessResource` 实体标识与属性的注册表。
#[derive(Clone, Default)]
pub struct BoundResourceAdapters {
    extractors: HashMap<TypeId, ExtractFn>,
}

impl BoundResourceAdapters {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register<R: AccessResource>(&mut self) -> &mut Self {
        self.extractors.insert(TypeId::of::<R>(), |any| {
            let resource = any
                .downcast_ref::<R>()
                .ok_or_else(|| AuthzError::InvalidEntityUid("resource type mismatch".to_owned()))?;
            Ok((resource.resource_uid()?, resource.resource_attrs()))
        });
        self
    }

    fn extract<R: Send + Sync + 'static>(
        &self,
        resource: &R,
    ) -> Result<Option<ExtractedResource>, AuthzError> {
        let Some(extract) = self.extractors.get(&TypeId::of::<R>()) else {
            return Ok(None);
        };
        extract(resource).map(Some)
    }
}

/// 按 input 的 `id` 取出记录的参数类型，seaorm 的 `Found<E>` 实现它；`Resource` 是授权判定的资源类型。
/// 绑定不做授权，`can` 由 [`authorize_bound`] 在取出记录之后经 `kxed_core::auth::Authorizer` 判定。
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

/// 强类型绑定资源直接走 `kxed_core::auth` 判定入口。
pub async fn authorize_bound_resource<A, R>(
    ctx: &AppCtx,
    action: A,
    resource: &R,
) -> Result<(), AppErr>
where
    A: ActionSet,
    R: AccessResource,
{
    ctx.auth().authorize(action, resource).await.map(|_| ())
}

/// `can` 的判定：每组任一动作放行，组与组都要满足。被拒绝时再判同一资源的 `view`：`view` 也不通过就返回与记录不存在逐字节相同的 404，调用方不能凭状态码枚举 id。
#[doc(hidden)]
pub async fn authorize_bound<R>(
    ctx: &AppCtx,
    groups: &[&[&str]],
    resource: &R,
) -> Result<(), AppErr>
where
    R: Send + Sync + 'static,
{
    if groups.is_empty() {
        return Ok(());
    }
    let principal = ctx.auth().principal().ok_or_else(AppErr::unauthorized)?;
    let auth_ctx = ctx.auth().auth_context();
    let extracted = match ctx.state::<BoundResourceAdapters>() {
        Some(adapters) => adapters.extract(resource)?,
        None => None,
    };
    let resource_type = std::any::type_name::<R>();

    for group in groups {
        let mut allowed = false;
        for action in *group {
            let req = build_request(
                principal.clone(),
                action,
                &auth_ctx,
                extracted.as_ref(),
                resource_type,
            );
            let decision = ctx.auth().inspect_request(&req).await?;
            if decision.is_allowed() {
                allowed = true;
                break;
            }
        }
        if !allowed {
            return Err(conceal(
                ctx,
                &principal,
                &auth_ctx,
                extracted.as_ref(),
                resource_type,
            )
            .await);
        }
    }
    Ok(())
}

fn build_request(
    principal: kxed_core::auth::PrincipalUid,
    action: &str,
    auth_ctx: &kxed_core::auth::AuthContext,
    extracted: Option<&(EntityUid, BTreeMap<String, AttrValue>)>,
    fallback_type: &str,
) -> AuthzRequest {
    let req = AuthzRequest::new(principal, action).with_context(auth_ctx.clone());
    match extracted {
        Some((uid, attrs)) => req.with_resource(uid.clone(), attrs.clone()),
        None => req.with_resource_type(fallback_type),
    }
}

async fn conceal(
    ctx: &AppCtx,
    principal: &kxed_core::auth::PrincipalUid,
    auth_ctx: &kxed_core::auth::AuthContext,
    extracted: Option<&(EntityUid, BTreeMap<String, AttrValue>)>,
    fallback_type: &str,
) -> AppErr {
    let req = build_request(
        principal.clone(),
        "view",
        auth_ctx,
        extracted,
        fallback_type,
    );
    match ctx.auth().inspect_request(&req).await {
        Ok(decision) if decision.is_allowed() => AppErr::forbidden(),
        Ok(_) => AppErr::not_found(),
        Err(error) => error,
    }
}
