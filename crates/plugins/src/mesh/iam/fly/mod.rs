//! 基于 `IamStore` trait 的内置 Fly 后台管理资源：`IamAppsResource` 与 `IamGrantsResource`。
//! 不直接依赖 SQL 表，切换 `MemoryIamStore`、`SqlIamStore` 或 `RedisIamStore` 均保持一致行为。

mod apps;
mod grants;

pub use apps::IamAppsResource;
pub use grants::IamGrantsResource;

use crate::mesh::iam::error::IamError;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use kxed_livecell::fly::account::{Operators, OperatorsError};
use kxed_livecell::fly::sdui::{ComponentFuture, Viewer};
use kxed_livecell::fly::{ResourceError, ResourceErrorKind};
use std::future::Future;
use std::sync::Arc;

type RoleOf = Arc<
    dyn Fn(Viewer) -> ComponentFuture<'static, Result<Option<String>, ResourceError>> + Send + Sync,
>;

#[derive(Clone)]
pub(super) struct OperatorCheck {
    operators: Operators,
    role_of: RoleOf,
}

impl OperatorCheck {
    pub(super) fn new<F, Fut>(operators: Operators, role_of: F) -> Result<Self, OperatorsError>
    where
        F: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<String>, ResourceError>> + Send + 'static,
    {
        operators.check(&[])?;
        let role_of: RoleOf = Arc::new(move |viewer| Box::pin(role_of(viewer)));
        Ok(Self { operators, role_of })
    }

    pub(super) async fn is_operator(&self, viewer: &Viewer) -> Result<bool, ResourceError> {
        if viewer.tenant() != Some(self.operators.tenant.as_str()) || viewer.subject().is_none() {
            return Ok(false);
        }
        let role = (self.role_of)(viewer.clone()).await?;
        Ok(role.is_some_and(|role| self.operators.roles.contains(&role)))
    }
}

pub(super) fn iam_error(error: IamError) -> ResourceError {
    match error {
        IamError::InvalidInput { .. } => ResourceError::operation(ResourceErrorKind::Invalid),
        IamError::Forbidden { .. } => ResourceError::operation(ResourceErrorKind::Denied),
        IamError::NotRegistered { .. }
        | IamError::Unavailable { .. }
        | IamError::Storage { .. }
        | IamError::Mesh(_) => ResourceError::operation(ResourceErrorKind::Failed),
    }
}

/// 将三元组 `(user_id, tenant_id, app_slug)` 编为 URL 安全的复合记录 ID，避免原始字段含分隔符导致路由/解析注入。
pub(super) fn encode_grant_id(user_id: &str, tenant_id: &str, app_slug: &str) -> String {
    format!(
        "{}.{}.{}",
        URL_SAFE_NO_PAD.encode(user_id.as_bytes()),
        URL_SAFE_NO_PAD.encode(tenant_id.as_bytes()),
        URL_SAFE_NO_PAD.encode(app_slug.as_bytes()),
    )
}

pub(super) fn decode_grant_id(id: &str) -> Option<(String, String, String)> {
    let mut parts = id.split('.');
    let u = parts.next()?;
    let t = parts.next()?;
    let a = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let user_id = String::from_utf8(URL_SAFE_NO_PAD.decode(u).ok()?).ok()?;
    let tenant_id = String::from_utf8(URL_SAFE_NO_PAD.decode(t).ok()?).ok()?;
    let app_slug = String::from_utf8(URL_SAFE_NO_PAD.decode(a).ok()?).ok()?;
    if user_id.is_empty() || tenant_id.is_empty() || app_slug.is_empty() {
        return None;
    }
    Some((user_id, tenant_id, app_slug))
}
