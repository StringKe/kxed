//! 同步扩展钩子：风控/人机校验 `before_auth_action`、1:1 `<p>_user_profiles` 事务联动与软删恢复清权钩子。

use crate::identity::compat::AuditActorStamp;
use crate::identity::error::IdentityError;
use crate::identity::model::{IdentityType, RequiredAction, User, UserIdentity};
use crate::identity::types::BindIdentityRequest;
use kxed_core::auth::BoxFuture;
use std::net::IpAddr;
use std::sync::Arc;

/// 触发风控前置校验的认证动作类别。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AuthActionKind {
    Register,
    Login,
    SendOtp,
    GuestCreate,
    GuestUpgrade,
    PasswordReset,
    EraseAccount,
    ReopenAccount,
    IssueApiKey,
}

/// 传递给风控/人机校验钩子的脱敏请求上下文。
#[derive(Clone, Debug, Default)]
pub struct RiskCtx {
    pub realm_id: String,
    pub client_ip: Option<IpAddr>,
    pub user_agent: Option<String>,
    pub device_id: Option<String>,
    pub identity_type: Option<IdentityType>,
    pub identifier_key: Option<String>,
    pub user_id: Option<i64>,
    /// 客户端提交的人机验证令牌（如 Turnstile / hCaptcha），透传给业务风控实现校验。
    pub captcha_token: Option<String>,
}

/// 风控前置裁决：放行、要求额外半认证合规动作（Step-Up）或直接拒绝。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RiskDecision {
    Allow,
    RequireActions(Vec<RequiredAction>),
    Deny { reason: String },
}

/// 统一身份同步扩展钩子：只承载必须同步拦截或同事务联动的业务扩展点。
pub trait IdentityHooks: Send + Sync + 'static {
    /// 认证前置风控/人机/异地 Step-Up 裁决钩子（默认放行）。
    fn before_auth_action<'a>(
        &'a self,
        _action: AuthActionKind,
        _risk: &'a RiskCtx,
    ) -> BoxFuture<'a, Result<RiskDecision, IdentityError>> {
        Box::pin(async { Ok(RiskDecision::Allow) })
    }

    /// 账号自助注销前置业务校验（如检查在途提现、未结清资金或未完成订单；默认放行）。
    fn before_erase_user<'a>(
        &'a self,
        _user: &'a User,
    ) -> BoxFuture<'a, Result<(), IdentityError>> {
        Box::pin(async { Ok(()) })
    }

    /// 绑定标识前置校验（应用可校验自定义用户名规则、限制自助绑定的类型或记录同步审计；默认放行）。
    fn before_bind_identity<'a>(
        &'a self,
        _user: &'a User,
        _req: &'a BindIdentityRequest,
    ) -> BoxFuture<'a, Result<(), IdentityError>> {
        Box::pin(async { Ok(()) })
    }

    /// 解绑标识前置校验（应用可阻止解绑受保护用户名/工号等标识；默认放行）。
    fn before_unbind_identity<'a>(
        &'a self,
        _user: &'a User,
        _identity: &'a UserIdentity,
        _actor: &'a AuditActorStamp,
    ) -> BoxFuture<'a, Result<(), IdentityError>> {
        Box::pin(async { Ok(()) })
    }

    /// 恢复软删或注销账号后触发的强制清权回调（清空旧角色、直接权限与超管标记，确保零权限起步）。
    fn on_reopen_clear_permissions<'a>(
        &'a self,
        _user: &'a User,
    ) -> BoxFuture<'a, Result<(), IdentityError>> {
        Box::pin(async { Ok(()) })
    }

    /// 业务 1:1 `<p>_user_profiles` 事务内创建钩子（与 `<p>_users` 写入同事务提交或回滚）。
    #[cfg(feature = "seaorm")]
    fn on_user_created_in_tx<'a>(
        &'a self,
        _tx: &'a sea_orm::DatabaseTransaction,
        _user: &'a User,
        _display_name: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(), IdentityError>> {
        Box::pin(async { Ok(()) })
    }

    /// 业务 1:1 `<p>_user_profiles` 事务内匿名化钩子（注销时清空联系方式等个人敏感资料）。
    #[cfg(feature = "seaorm")]
    fn on_user_erased_in_tx<'a>(
        &'a self,
        _tx: &'a sea_orm::DatabaseTransaction,
        _user: &'a User,
    ) -> BoxFuture<'a, Result<(), IdentityError>> {
        Box::pin(async { Ok(()) })
    }
}

/// 默认无副作用钩子实现。
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopIdentityHooks;

impl IdentityHooks for NoopIdentityHooks {}

/// 类型擦除的共享钩子句柄。
pub type SharedIdentityHooks = Arc<dyn IdentityHooks>;
