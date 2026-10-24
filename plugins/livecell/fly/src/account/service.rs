use super::{
    AccountAdminRef, AccountError, AccountLogin, AccountPrincipal, AccountProfile, AccountTenant,
    NewAccount, PendingTotp,
};
use kxed_livecell_sdui::Viewer;
use std::future::Future;
use std::net::IpAddr;
use std::sync::Arc;

/// service 拥有账户存储、密码哈希和跨实例限流；身份变更必须原子更新安全戳。实现方把方法写成 `async fn`。
pub trait AccountService: Send + Sync + 'static {
    /// `source` 是 host 解析出的请求来源。失败必须同时按（用户名, 来源）、来源与账户计数：只按账户计数时，
    /// 任何人对已知用户名连错几次就能把它锁住。不存在的用户名同样计数并做同成本的密码校验，
    /// 否则响应序列会透露用户名是否存在。
    fn login(
        &self,
        username: &str,
        password: &str,
        source: Option<IpAddr>,
    ) -> impl Future<Output = Result<AccountLogin, AccountError>> + Send;

    /// `principal` 是 `AccountLogin::Challenge` 给出的那一个。验证码和恢复码只允许消费一次，过期挑战和已变更的安全戳必须拒绝。
    /// 失败次数按账户计数并限流，新挑战不重置计数。
    fn challenge(
        &self,
        principal: &AccountPrincipal,
        code: &str,
    ) -> impl Future<Output = Result<AccountPrincipal, AccountError>> + Send;

    fn is_session_valid(
        &self,
        viewer: &Viewer,
        security_stamp: &str,
    ) -> impl Future<Output = Result<bool, AccountError>> + Send;

    fn allows(
        &self,
        panel: &str,
        viewer: &Viewer,
        path: &str,
    ) -> impl Future<Output = Result<bool, AccountError>> + Send;

    fn profile(
        &self,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<AccountProfile, AccountError>> + Send;

    fn update_profile(
        &self,
        viewer: &Viewer,
        display_name: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send;

    fn change_password(
        &self,
        viewer: &Viewer,
        current: &str,
        password: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send;

    fn tenants(
        &self,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<Vec<AccountTenant>, AccountError>> + Send;

    /// `tenants` 的同一顺序里至多取 `limit` 个，`search` 给出时只取 id 或名称含它（不区分大小写）的；顶栏、登录落点与账户页只要一部分时用它。
    /// 缺省取 `tenants` 再截取，成员很多的 service 应当覆写成带上限的查询。
    fn tenants_capped(
        &self,
        viewer: &Viewer,
        search: Option<&str>,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<AccountTenant>, AccountError>> + Send {
        async move { Ok(cap_tenants(self.tenants(viewer).await?, search, limit)) }
    }

    /// 核对成员资格：viewer 是这个租户的成员时返回它，不是成员时为 `None`；管理面的 `AccountAdmin::find_tenant(id)` 只看租户是否存在。
    /// 缺省取 `tenants` 再查找，成员很多的 service 应当覆写成按租户的单条查询。
    fn find_member_tenant(
        &self,
        viewer: &Viewer,
        tenant: &str,
    ) -> impl Future<Output = Result<Option<AccountTenant>, AccountError>> + Send {
        async move {
            let tenants = self.tenants(viewer).await?;
            Ok(tenants.into_iter().find(|candidate| candidate.id == tenant))
        }
    }

    /// 列表展示不是授权，切换和每次业务操作都必须重新确认成员关系。
    fn select_tenant(
        &self,
        viewer: &Viewer,
        tenant: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send;

    /// 待启用的密钥要有期限；TOTP 密钥加密存储，恢复码要有足够的熵并加盐摘要后保存。
    fn begin_totp(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> impl Future<Output = Result<PendingTotp, AccountError>> + Send;

    fn confirm_totp(
        &self,
        viewer: &Viewer,
        code: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send;

    /// 验证码计入 `challenge` 的同一份每账户失败计数：密码复核成功不能把猜码次数清零。
    fn disable_totp(
        &self,
        viewer: &Viewer,
        password: &str,
        code: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send;

    /// 后台对别人做停用、重置密码、清除两步验证或删除之前核对调用者自己的密码，失败计数与改密共用；密码不符返回 `InvalidCredentials`。
    /// 缺省返回 `Denied`：没有覆写的 service 上，用户管理页的这几个操作一律被拒。
    fn confirm_password(
        &self,
        _viewer: &Viewer,
        _password: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        async { Err(AccountError::Denied) }
    }

    /// 自助注册：开户（显示名、密码规则同 [`super::AccountAdmin::create_user`]）并返回建立登录用的 principal，新账户不加入任何租户。
    /// `source` 同 `login`：每次注册都要计入这个来源的额度，成功与失败都不退，否则同一来源能批量开户或逐个探测用户名；满额返回 `RateLimited`。
    /// 缺省返回 `Denied`：没有覆写的 service 上，注册页与 `FlyAccounts::register` 一律被拒。
    fn register(
        &self,
        _account: NewAccount<'_>,
        _source: Option<IpAddr>,
    ) -> impl Future<Output = Result<AccountPrincipal, AccountError>> + Send {
        async { Err(AccountError::Denied) }
    }

    /// 开户、建租户与成员管理：实现了 [`super::AccountAdmin`] 的 service 返回 `Some(AccountAdminRef::new(self))`；
    /// 不支持这些写入的保持缺省 `None`，`fly` 运维命令随之报错。
    fn admin_ref(&self) -> Option<AccountAdminRef<'_>> {
        None
    }

    /// 账户所属的 guard，`FlyAccounts` 在 start 其余步骤都成功后传入，应用只在 `FlyAccounts::with_guard` 写一次；已绑定别的 guard 时返回 `false`，start 报配置错误。
    /// 缺省实现不核对 guard；按 viewer 读写账户的实现放一个 [`super::GuardBinding`]，这里写 `self.guard.set(guard)`，每个按 viewer 读写的方法经 `self.guard.account_id_of(viewer)` 取账户 id。
    fn set_guard(&self, _guard: &str) -> bool {
        true
    }

    /// 撤回一次成立的 `set_guard(guard)`，`FlyAccounts` 在停机与回滚时调用；用 [`super::GuardBinding`] 时写 `self.guard.clear(guard)`，全部撤回后 `account_id_of` 一律返回 `Unavailable`。
    fn clear_guard(&self, _guard: &str) {}
}

/// [`AccountService::tenants_capped`] 的缺省语义，自己覆写的 service 对已取到的成员租户套用同一规则。
pub fn cap_tenants(
    mut tenants: Vec<AccountTenant>,
    search: Option<&str>,
    limit: usize,
) -> Vec<AccountTenant> {
    if let Some(search) = search.map(str::to_lowercase) {
        tenants.retain(|tenant| {
            tenant.id.to_lowercase().contains(&search)
                || tenant.name.to_lowercase().contains(&search)
        });
    }
    tenants.truncate(limit);
    tenants
}

/// 账户 service 同时交给 `FlyAccounts` 与应用自己的 handler 时传它的 `Arc`。
impl<S: AccountService> AccountService for Arc<S> {
    fn login(
        &self,
        username: &str,
        password: &str,
        source: Option<IpAddr>,
    ) -> impl Future<Output = Result<AccountLogin, AccountError>> + Send {
        S::login(self, username, password, source)
    }

    fn challenge(
        &self,
        principal: &AccountPrincipal,
        code: &str,
    ) -> impl Future<Output = Result<AccountPrincipal, AccountError>> + Send {
        S::challenge(self, principal, code)
    }

    fn is_session_valid(
        &self,
        viewer: &Viewer,
        security_stamp: &str,
    ) -> impl Future<Output = Result<bool, AccountError>> + Send {
        S::is_session_valid(self, viewer, security_stamp)
    }

    fn allows(
        &self,
        panel: &str,
        viewer: &Viewer,
        path: &str,
    ) -> impl Future<Output = Result<bool, AccountError>> + Send {
        S::allows(self, panel, viewer, path)
    }

    fn profile(
        &self,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<AccountProfile, AccountError>> + Send {
        S::profile(self, viewer)
    }

    fn update_profile(
        &self,
        viewer: &Viewer,
        display_name: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        S::update_profile(self, viewer, display_name)
    }

    fn change_password(
        &self,
        viewer: &Viewer,
        current: &str,
        password: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        S::change_password(self, viewer, current, password)
    }

    fn tenants(
        &self,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<Vec<AccountTenant>, AccountError>> + Send {
        S::tenants(self, viewer)
    }

    fn tenants_capped(
        &self,
        viewer: &Viewer,
        search: Option<&str>,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<AccountTenant>, AccountError>> + Send {
        S::tenants_capped(self, viewer, search, limit)
    }

    fn find_member_tenant(
        &self,
        viewer: &Viewer,
        tenant: &str,
    ) -> impl Future<Output = Result<Option<AccountTenant>, AccountError>> + Send {
        S::find_member_tenant(self, viewer, tenant)
    }

    fn select_tenant(
        &self,
        viewer: &Viewer,
        tenant: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        S::select_tenant(self, viewer, tenant)
    }

    fn begin_totp(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> impl Future<Output = Result<PendingTotp, AccountError>> + Send {
        S::begin_totp(self, viewer, password)
    }

    fn confirm_totp(
        &self,
        viewer: &Viewer,
        code: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        S::confirm_totp(self, viewer, code)
    }

    fn disable_totp(
        &self,
        viewer: &Viewer,
        password: &str,
        code: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        S::disable_totp(self, viewer, password, code)
    }

    fn confirm_password(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        S::confirm_password(self, viewer, password)
    }

    fn register(
        &self,
        account: NewAccount<'_>,
        source: Option<IpAddr>,
    ) -> impl Future<Output = Result<AccountPrincipal, AccountError>> + Send {
        S::register(self, account, source)
    }

    fn admin_ref(&self) -> Option<AccountAdminRef<'_>> {
        S::admin_ref(self)
    }

    fn set_guard(&self, guard: &str) -> bool {
        S::set_guard(self, guard)
    }

    fn clear_guard(&self, guard: &str) {
        S::clear_guard(self, guard)
    }
}
