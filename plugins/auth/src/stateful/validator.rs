use super::{AuthError, StoredAuthSession};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// 认证记录对应的账户状态实时校验器契约（核验账户未停用、未删除且安全戳一致）。
pub trait AuthSessionValidator: Send + Sync + 'static {
    /// 核验 `session` 指向的账户主体当前是否仍然有效。
    fn is_valid(
        &self,
        session: &StoredAuthSession,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send;
}

impl<V: AuthSessionValidator> AuthSessionValidator for Arc<V> {
    fn is_valid(
        &self,
        session: &StoredAuthSession,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send {
        AuthSessionValidator::is_valid(&**self, session)
    }
}

pub(crate) trait ErasedValidator: Send + Sync + 'static {
    fn is_valid<'a>(&'a self, session: &'a StoredAuthSession) -> ValidFuture<'a>;
}

type ValidFuture<'a> = Pin<Box<dyn Future<Output = Result<bool, AuthError>> + Send + 'a>>;

impl<V: AuthSessionValidator> ErasedValidator for V {
    fn is_valid<'a>(&'a self, session: &'a StoredAuthSession) -> ValidFuture<'a> {
        Box::pin(AuthSessionValidator::is_valid(self, session))
    }
}

pub(crate) type SharedValidator = Arc<dyn ErasedValidator>;

pub(crate) fn share(validator: impl AuthSessionValidator) -> SharedValidator {
    Arc::new(validator)
}
