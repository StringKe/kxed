//! 可信租户标识：只从已认证身份或显式的 [`TenantId::trusted`] 得到，请求参数不能隐式变成租户。

mod route;

pub use route::{tenant_route, TenantRoute, TenantRouteService};

use super::{Identity, IdentityError, RequestContext};
use crate::{AppCtx, AppErr};
use axum::extract::FromRequestParts;
use axum::http::{request::Parts, StatusCode};
use std::fmt::{Debug, Display, Formatter};
use std::ops::Deref;
use std::sync::Arc;

/// 有身份但身份不属于任何租户：403。
pub const TENANT_REQUIRED: &str = "tenant_required";
/// 路径里的租户与身份的租户不一致：403。
pub const TENANT_MISMATCH: &str = "tenant_mismatch";

const MAX_TENANT_BYTES: usize = 256;

/// 当前操作所属的租户。没有 `From<&str>` 与 `From<i64>`：路径、查询串与请求体里的值不能直接当作租户。
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TenantId(Arc<str>);

impl TenantId {
    /// Task、Cron 与运维命令没有请求身份时使用：`tenant` 必须来自服务端自己保存的数据，例如任务参数里由 handler 写入的租户。
    /// 长度规则与 `Identity::with_tenant` 相同。
    pub fn trusted(tenant: impl Into<Arc<str>>) -> Result<Self, IdentityError> {
        let tenant = tenant.into();
        if tenant.is_empty() {
            return Err(IdentityError::Empty("tenant"));
        }
        if tenant.len() > MAX_TENANT_BYTES {
            return Err(IdentityError::TooLong {
                field: "tenant",
                limit: MAX_TENANT_BYTES,
            });
        }
        Ok(Self(tenant))
    }

    /// 身份不属于任何租户时返回 `None`。
    pub fn from_identity(identity: &Identity) -> Option<Self> {
        identity.tenant().map(|tenant| Self(Arc::from(tenant)))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for TenantId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Debug for TenantId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        Debug::fmt(&*self.0, formatter)
    }
}

/// 能给出可信租户的上下文；按租户读写数据的 API 都以它为参数，handler 里传 `&ctx` 或 `&tenant`。
pub trait TenantSource {
    /// 没有身份 401 `unauthorized`，认证存储不可用 503，身份不属于任何租户 403 `tenant_required`。
    fn tenant_id(&self) -> Result<TenantId, AppErr>;
}

impl TenantSource for TenantId {
    fn tenant_id(&self) -> Result<TenantId, AppErr> {
        Ok(self.clone())
    }
}

impl TenantSource for CurrentTenant {
    fn tenant_id(&self) -> Result<TenantId, AppErr> {
        Ok(self.0.clone())
    }
}

impl TenantSource for RequestContext {
    fn tenant_id(&self) -> Result<TenantId, AppErr> {
        resolve(self.identity(), self.identity_unavailable())
    }
}

/// 取路由 primary guard 身份的租户；Task、Cron 等没有请求的上下文回 401，改用 [`TenantId::trusted`]。
impl TenantSource for AppCtx {
    fn tenant_id(&self) -> Result<TenantId, AppErr> {
        resolve(self.identity(), self.identity_unavailable())
    }
}

fn resolve(identity: Option<Arc<Identity>>, unavailable: bool) -> Result<TenantId, AppErr> {
    match identity {
        Some(identity) => TenantId::from_identity(&identity).ok_or_else(tenant_required),
        None if unavailable => Err(AppErr::authentication_unavailable()),
        None => Err(AppErr::unauthorized()),
    }
}

fn tenant_required() -> AppErr {
    AppErr::new(StatusCode::FORBIDDEN, "tenant required").with_code(TENANT_REQUIRED)
}

/// handler 参数里的当前租户，取路由 primary guard 身份的租户，失败的响应同 [`TenantSource::tenant_id`]：
/// ```
/// use kxed_core::CurrentTenant;
///
/// async fn show(tenant: CurrentTenant) -> String {
///     tenant.as_str().to_owned()
/// }
/// let _: axum::Router = axum::Router::new().route("/orders", axum::routing::get(show));
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurrentTenant(TenantId);

impl CurrentTenant {
    pub fn into_inner(self) -> TenantId {
        self.0
    }
}

impl Deref for CurrentTenant {
    type Target = TenantId;

    fn deref(&self) -> &TenantId {
        &self.0
    }
}

impl<S: Send + Sync> FromRequestParts<S> for CurrentTenant {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, AppErr> {
        parts
            .extensions
            .get::<RequestContext>()
            .ok_or_else(AppErr::request_context_unavailable)?
            .tenant_id()
            .map(Self)
    }
}

#[cfg(test)]
mod tests;
