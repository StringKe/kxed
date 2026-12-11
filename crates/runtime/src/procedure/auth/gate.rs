//! 流水线的 1 到 4 步：解析调用方身份、暴露检查、role 与 permission、入口层。

use super::caller::{Origin, Source};
use super::{Caller, ProcedureAuthRegistry};
use crate::procedure::{Access, Checks, LayerKey, ProcedureDescriptor, ProcedureLayers};
use futures_util::future::BoxFuture;
use kxed_core::auth::{AuthzRequest, Initiator, RouteAuthDecl};
use kxed_core::{AppCtx, AppErr, Identity, RequestContext, StatusCode, TaskIdentity, TenantId};
use std::sync::Arc;

/// 路径级授权插件（如 `AuthorizationPlugin`）注册的 procedure 入口钩子：让不经 HTTP 路径中间件逐条裁决的适配器（WS、MCP、gRPC、TCP、UDP）同步遵守路径策略与 `deny` 规则。
pub trait ProcedureAuthorizer: Send + Sync + 'static {
    fn authorize<'a>(
        &'a self,
        ctx: &'a AppCtx,
        who: Option<&'a Identity>,
        descriptor: &'static ProcedureDescriptor,
    ) -> BoxFuture<'a, Result<(), AppErr>>;
}

/// 通过入口检查的调用：`scope` 是函数体拿到的 ctx，身份已写入它的请求上下文。
pub(crate) struct Admitted {
    pub(crate) scope: AppCtx,
    pub(crate) who: Option<Arc<Identity>>,
    pub(crate) checks: Checks,
}

pub(crate) async fn admit(
    ctx: &AppCtx,
    caller: &Caller,
    descriptor: &'static ProcedureDescriptor,
) -> Result<Admitted, AppErr> {
    admit_with(ctx, caller, descriptor, true).await
}

/// `entry` 为 false 时是界面的预检（能不能点、表单能不能过）：不扣限流，不要求近期认证。
pub(crate) async fn admit_with(
    ctx: &AppCtx,
    caller: &Caller,
    descriptor: &'static ProcedureDescriptor,
    entry: bool,
) -> Result<Admitted, AppErr> {
    expose(caller, descriptor)?;
    let admitted = match &caller.0 {
        Source::Ambient(_) => ambient(ctx, descriptor).await?,
        Source::Credential(_, credential) => {
            let who = credential_identity(ctx, credential, descriptor).await?;
            scoped(ctx, who, None, true)?
        }
        Source::System {
            tenant,
            on_behalf_of,
        } => system(ctx, tenant.clone(), on_behalf_of.as_ref())?,
        Source::Delegated { who } => scoped(ctx, Some(Arc::new(Identity::clone(who))), None, true)?,
    };
    if admitted.checks.policy {
        if let Some(auth_registry) = ctx.state::<ProcedureAuthRegistry>() {
            if let Some(RouteAuthDecl::Action(action_id)) = auth_registry.get(descriptor.name) {
                let principal = admitted
                    .scope
                    .auth()
                    .principal()
                    .ok_or_else(AppErr::unauthorized)?;
                let auth_ctx = admitted.scope.auth().auth_context();
                let req = AuthzRequest::new(principal, action_id.clone()).with_context(auth_ctx);
                admitted.scope.auth().authorize_request(&req).await?;
            }
        }
        if caller.is_external() && needs_transport_authz(caller.meta().transport) {
            if let Some(authorizer) = ctx.state::<Arc<dyn ProcedureAuthorizer>>() {
                authorizer
                    .authorize(&admitted.scope, admitted.who.as_deref(), descriptor)
                    .await?;
            }
        }
        grant(&admitted, &descriptor.access).await?;
    }
    if entry && caller.is_external() {
        recent_auth(&admitted, caller, descriptor)?;
        layers(ctx, &admitted, caller, descriptor).await?;
    }
    Ok(admitted)
}

fn needs_transport_authz(transport: &str) -> bool {
    matches!(transport, "ws" | "mcp" | "grpc" | "jsonrpc" | "tcp" | "udp")
}

/// 对外入口只接受非 `internal`，系统身份只接受 `internal`；两种拒绝与未知名字都是同一个 404。
pub(crate) fn expose(caller: &Caller, descriptor: &ProcedureDescriptor) -> Result<(), AppErr> {
    let hidden = (caller.is_external() && descriptor.internal)
        || (caller.is_system() && !descriptor.internal);
    if hidden {
        return Err(AppErr::not_found());
    }
    Ok(())
}

async fn ambient(ctx: &AppCtx, descriptor: &ProcedureDescriptor) -> Result<Admitted, AppErr> {
    let who = if descriptor.public {
        ctx.identity()
    } else {
        Some(ctx.require_identity().await?)
    };
    Ok(Admitted {
        scope: ctx.clone(),
        who,
        checks: Checks { policy: true },
    })
}

/// `public` 的 procedure 与 `ambient` 一致：凭据失效或过期只是没有身份，不拦调用；其余 procedure 照常 401。
pub(crate) async fn credential_identity(
    ctx: &AppCtx,
    credential: &super::Credential,
    descriptor: &ProcedureDescriptor,
) -> Result<Option<Arc<Identity>>, AppErr> {
    let Some(resolution) = ctx.state::<super::IdentityResolution>() else {
        return if descriptor.public {
            Ok(None)
        } else {
            Err(AppErr::authentication_unavailable())
        };
    };
    match resolution
        .resolve(credential.clone(), Initiator::Client)
        .await
    {
        Ok(who) => Ok(Some(who)),
        Err(error) if descriptor.public && error.status() == StatusCode::UNAUTHORIZED => Ok(None),
        Err(error) => Err(error),
    }
}

fn system(
    ctx: &AppCtx,
    tenant: Option<TenantId>,
    on_behalf_of: Option<&TaskIdentity>,
) -> Result<Admitted, AppErr> {
    let who = on_behalf_of.map(|who| Arc::new(Identity::clone(who)));
    let policy = who.is_some();
    scoped(ctx, who, tenant, policy)
}

pub(crate) fn scoped(
    ctx: &AppCtx,
    who: Option<Arc<Identity>>,
    tenant: Option<TenantId>,
    policy: bool,
) -> Result<Admitted, AppErr> {
    let request = match ctx.request_context() {
        Some(parent) => parent.fork_scoped_identity(ctx.app_state(), who.clone()),
        None => {
            let request = RequestContext::new("procedure", ctx.app_state());
            if let Some(who) = &who {
                request
                    .set_identity(who.clone())
                    .map_err(AppErr::internal)?;
            }
            request
        }
    };
    let scope = ctx.rescoped(request, tenant);
    Ok(Admitted {
        scope,
        who,
        checks: Checks { policy },
    })
}

/// 经统一 [`kxed_core::auth::Authorizer`] 逐组判定入口动作/角色约束；未授权的调用方拿不到字段错误，所以排在校验之前。
pub(crate) async fn grant(admitted: &Admitted, access: &Access) -> Result<(), AppErr> {
    if !access.needs_grants() {
        return Ok(());
    }
    let principal = admitted
        .scope
        .auth()
        .principal()
        .ok_or_else(AppErr::unauthorized)?;
    let auth_ctx = admitted.scope.auth().auth_context();

    for group in access.roles {
        let mut allowed = false;
        for role in *group {
            let req = AuthzRequest::new(principal.clone(), format!("role:{role}"))
                .with_context(auth_ctx.clone());
            let decision = admitted.scope.auth().inspect_request(&req).await?;
            if decision.is_allowed() {
                allowed = true;
                break;
            }
        }
        if !allowed {
            return Err(AppErr::forbidden());
        }
    }

    for group in access.permissions {
        let mut allowed = false;
        for permission in *group {
            let req = AuthzRequest::new(principal.clone(), (*permission).to_owned())
                .with_context(auth_ctx.clone());
            let decision = admitted.scope.auth().inspect_request(&req).await?;
            if decision.is_allowed() {
                allowed = true;
                break;
            }
        }
        if !allowed {
            return Err(AppErr::forbidden());
        }
    }

    Ok(())
}

fn recent_auth(
    admitted: &Admitted,
    caller: &Caller,
    descriptor: &'static ProcedureDescriptor,
) -> Result<(), AppErr> {
    let Some(max_age) = descriptor.recent_auth else {
        return Ok(());
    };
    let who = admitted.who.as_deref().ok_or_else(AppErr::unauthorized)?;
    let verifier = admitted
        .scope
        .state::<Arc<dyn super::RecentAuthVerifier>>()
        .ok_or_else(super::recent_auth::not_registered)?;
    verifier.verify(
        &admitted.scope,
        who,
        caller.meta().confirmation.as_deref(),
        max_age,
    )
}

async fn layers(
    ctx: &AppCtx,
    admitted: &Admitted,
    caller: &Caller,
    descriptor: &'static ProcedureDescriptor,
) -> Result<(), AppErr> {
    if descriptor.layers.is_empty() {
        return Ok(());
    }
    let key = layer_key(admitted, caller)?;
    let registered = ctx.state::<ProcedureLayers>();
    for used in descriptor.layers {
        let layer = registered
            .as_deref()
            .and_then(|layers| layers.get(used.name))
            .ok_or_else(|| {
                AppErr::wiring(format!(
                    "procedure `{}` uses the unregistered layer `{}`",
                    descriptor.name, used.name
                ))
            })?;
        layer
            .before(&admitted.scope, descriptor, &key, (used.argument)())
            .await?;
    }
    Ok(())
}

fn layer_key(admitted: &Admitted, caller: &Caller) -> Result<LayerKey, AppErr> {
    if let Some(who) = &admitted.who {
        return Ok(LayerKey::Caller {
            guard: who.guard().as_str().to_owned(),
            subject: who.subject().to_owned(),
            tenant: who.tenant().map(ToOwned::to_owned),
        });
    }
    match (caller.origin(), caller.client_ip()) {
        (Some(Origin::Remote { .. }), Some(ip)) => Ok(LayerKey::Ip(ip)),
        // 本机 IPC 没有 IP，匿名调用共用回环地址这一个计数键。
        (Some(Origin::Local), _) => Ok(LayerKey::Ip(std::net::IpAddr::from([127, 0, 0, 1]))),
        _ => Err(AppErr::unauthorized()),
    }
}
