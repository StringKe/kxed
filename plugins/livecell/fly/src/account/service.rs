use super::{
    AccountChallenge, AccountError, AccountLogin, AccountPrincipal, AccountProfile, AccountTenant,
    TotpEnrollment,
};
use kxed_livecell_sdui::{ComponentFuture, Viewer};
use std::net::IpAddr;

pub type AccountFuture<'a, T> = ComponentFuture<'a, Result<T, AccountError>>;

/// service 拥有账户存储、密码哈希和跨实例限流；身份变更必须原子更新安全戳。
pub trait AccountService: Send + Sync + 'static {
    /// `source` 是 host 解析出的请求来源。失败必须同时按（用户名, 来源）、来源与账户计数：只按账户计数时，
    /// 任何人对已知用户名连错几次就能把它锁住。不存在的用户名同样计数并做同成本的密码校验，
    /// 否则响应序列会透露用户名是否存在。
    fn login<'a>(
        &'a self,
        username: &'a str,
        password: &'a str,
        source: Option<IpAddr>,
    ) -> AccountFuture<'a, AccountLogin>;

    /// 验证码和恢复码只允许消费一次，过期挑战和已变更的安全戳必须拒绝。
    /// 失败次数按账户计数并限流，新挑战不重置计数。
    fn challenge<'a>(
        &'a self,
        challenge: &'a AccountChallenge,
        code: &'a str,
    ) -> AccountFuture<'a, AccountPrincipal>;

    fn session_valid<'a>(
        &'a self,
        viewer: &'a Viewer,
        security_stamp: &'a str,
    ) -> AccountFuture<'a, bool>;

    fn allows<'a>(
        &'a self,
        panel: &'a str,
        viewer: &'a Viewer,
        path: &'a str,
    ) -> AccountFuture<'a, bool>;

    fn profile<'a>(&'a self, viewer: &'a Viewer) -> AccountFuture<'a, AccountProfile>;

    fn update_profile<'a>(
        &'a self,
        viewer: &'a Viewer,
        display_name: &'a str,
    ) -> AccountFuture<'a, ()>;

    fn change_password<'a>(
        &'a self,
        viewer: &'a Viewer,
        current: &'a str,
        password: &'a str,
    ) -> AccountFuture<'a, ()>;

    fn tenants<'a>(&'a self, viewer: &'a Viewer) -> AccountFuture<'a, Vec<AccountTenant>>;

    /// 列表展示不是授权，切换和每次业务操作都必须重新确认成员关系。
    fn select_tenant<'a>(&'a self, viewer: &'a Viewer, tenant: &'a str) -> AccountFuture<'a, ()>;

    /// 待启用的密钥要有期限；TOTP 密钥加密存储，恢复码要有足够的熵并加盐摘要后保存。
    fn begin_totp<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
    ) -> AccountFuture<'a, TotpEnrollment>;

    fn confirm_totp<'a>(&'a self, viewer: &'a Viewer, code: &'a str) -> AccountFuture<'a, ()>;

    /// 验证码计入 `challenge` 的同一份每账户失败计数：密码复核成功不能把猜码次数清零。
    fn disable_totp<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
        code: &'a str,
    ) -> AccountFuture<'a, ()>;
}
