mod arc;

use super::{
    AccountAdminRef, AccountCompliance, AccountError, AccountLogin, AccountPrincipal,
    AccountProfile, AccountTenant, DEFAULT_TENANT, DEFAULT_TENANT_NAME, NewAccount, PendingTotp,
};
use crate::sdui::Viewer;
use std::future::Future;
use std::net::IpAddr;

/// service 拥有账户存储、密码哈希和跨实例限流；身份变更必须原子更新安全戳。实现方把方法写成 `async fn`。
pub trait AccountService: Send + Sync + 'static {
    /// 按 `identifier` 与请求 `source` 校验登录并分别限流，不存在的标识同样计数并做同成本密码校验。
    /// 缺省返回 `Denied`：无密码或外部 SSO 账户服务不必实现它。
    fn login(
        &self,
        _identifier: &str,
        _password: &str,
        _source: Option<IpAddr>,
    ) -> impl Future<Output = Result<AccountLogin, AccountError>> + Send {
        async { Err(AccountError::Denied) }
    }

    /// `principal` 是 `AccountLogin::Challenge` 给出的那一个。验证码和恢复码只允许消费一次，过期挑战和已变更的安全戳必须拒绝。
    /// 失败次数按账户计数并限流，新挑战不重置计数；缺省返回 `Denied`，未启用 Fly 内置两步验证的账户服务不必实现它。
    fn challenge(
        &self,
        _principal: &AccountPrincipal,
        _code: &str,
    ) -> impl Future<Output = Result<AccountPrincipal, AccountError>> + Send {
        async { Err(AccountError::Denied) }
    }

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

    /// 查询账户合规状态（是否需首次改密、是否已绑定 TOTP）；缺省基于 `profile()` 推导。
    fn compliance_state(
        &self,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<AccountCompliance, AccountError>> + Send {
        async move {
            let profile = self.profile(viewer).await?;
            Ok(AccountCompliance {
                must_change_password: false,
                totp_enabled: profile.totp_enabled,
            })
        }
    }

    /// 账户服务侧是否要求当前主体强制绑定 TOTP（例如统一身份内核开启 `require_mfa_all` 热覆盖）；缺省 `false`。
    fn requires_totp_enrollment(
        &self,
        _viewer: &Viewer,
    ) -> impl Future<Output = Result<bool, AccountError>> + Send {
        async { Ok(false) }
    }

    fn update_profile(
        &self,
        viewer: &Viewer,
        display_name: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send;

    /// `current` 不符时计入登录的同一份账户失败计数，等待期内返回 `RateLimited`；`begin_totp` 与 `confirm_totp` 同此。
    /// 缺省返回 `Denied`：无密码或外部认证账户服务不必实现它。
    fn change_password(
        &self,
        _viewer: &Viewer,
        _current: &str,
        _password: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        async { Err(AccountError::Denied) }
    }

    /// 首次登录强制改密：仅在账户有效且处于 `must_change_password = true` 时更新密码、清零标记并原子轮换安全戳。
    /// 非强制改密状态必须返回 `AccountError::Denied`，不能成为免旧密码改密通用入口。
    fn complete_forced_password_change(
        &self,
        _viewer: &Viewer,
        _password: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        async { Err(AccountError::Denied) }
    }

    /// 缺省返回单租户默认组织（`default`），无需多租户的自定义业务表不必覆写。
    fn tenants(
        &self,
        _viewer: &Viewer,
    ) -> impl Future<Output = Result<Vec<AccountTenant>, AccountError>> + Send {
        async {
            Ok(vec![AccountTenant {
                id: DEFAULT_TENANT.to_owned(),
                name: DEFAULT_TENANT_NAME.to_owned(),
            }])
        }
    }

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
    /// 缺省仅放行默认组织（`default`），其余返回 `NotMember`，无需多租户的自定义业务表不必覆写。
    fn select_tenant(
        &self,
        _viewer: &Viewer,
        tenant: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        let allowed = tenant == DEFAULT_TENANT;
        async move {
            if allowed {
                Ok(())
            } else {
                Err(AccountError::NotMember)
            }
        }
    }

    /// 待启用的密钥要有期限；TOTP 密钥加密存储，恢复码要有足够的熵并加盐摘要后保存。
    /// 缺省返回 `Denied`：无密码或未启用 Fly 内置 TOTP 的账户服务不必实现它。
    fn begin_totp(
        &self,
        _viewer: &Viewer,
        _password: &str,
    ) -> impl Future<Output = Result<PendingTotp, AccountError>> + Send {
        async { Err(AccountError::Denied) }
    }

    /// 强制两步验证合规流程发起 TOTP 绑定（无需重复输入密码）：调用方必须已核验当前会话有效且账号命中强制 TOTP 策略；
    /// 已启用 TOTP 时返回 `AccountError::Conflict`。缺省返回 `Denied`。
    fn begin_forced_totp(
        &self,
        _viewer: &Viewer,
    ) -> impl Future<Output = Result<PendingTotp, AccountError>> + Send {
        async { Err(AccountError::Denied) }
    }

    /// 缺省返回 `Denied`：未启用 Fly 内置 TOTP 的账户服务不必实现它。
    fn confirm_totp(
        &self,
        _viewer: &Viewer,
        _code: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        async { Err(AccountError::Denied) }
    }

    /// 验证码计入 `challenge` 的同一份每账户失败计数：密码复核成功不能把猜码次数清零。
    /// 缺省返回 `Denied`：无密码或未启用 Fly 内置 TOTP 的账户服务不必实现它。
    fn disable_totp(
        &self,
        _viewer: &Viewer,
        _password: &str,
        _code: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        async { Err(AccountError::Denied) }
    }

    /// 校验当前 6 位 TOTP 验证码后原子作废旧恢复码并生成新一批恢复码，返回明文供一次性展示。
    /// 失败计数与 `challenge` 共用；缺省返回 `Denied`。
    fn regenerate_recovery_codes(
        &self,
        _viewer: &Viewer,
        _code: &str,
    ) -> impl Future<Output = Result<Vec<String>, AccountError>> + Send {
        async { Err(AccountError::Denied) }
    }

    /// 返回当前 `viewer` 对应的最新 [`AccountPrincipal`]（含最新安全戳），用于安全戳轮换后原地续签当前会话而撤销其余会话。
    /// 缺省返回 `Ok(None)`。
    fn current_principal(
        &self,
        _viewer: &Viewer,
    ) -> impl Future<Output = Result<Option<AccountPrincipal>, AccountError>> + Send {
        async { Ok(None) }
    }

    /// 账户是否支持本地密码凭据；无密码、OTP 或外部 SSO 账户服务覆写为 `false` 后，后台账户页自动隐藏修改密码表单与基于当前密码的 TOTP 启停表单。
    fn supports_password(&self) -> bool {
        true
    }

    /// 后台对别人做停用、重置密码、清除两步验证或删除之前核对调用者自己的密码，失败计数与改密共用；密码不符返回 `InvalidCredentials`。
    /// 缺省返回 `Denied`：没有覆写的 service 上，用户管理页的这几个操作一律被拒。
    fn confirm_password(
        &self,
        _viewer: &Viewer,
        _password: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        async { Err(AccountError::Denied) }
    }

    /// 后台敏感操作的二次确认：缺省在 `factor == "password"` 时委托给 [`Self::confirm_password`]，其余因素返回 `Denied`。
    /// 自定义无密码服务可覆写它以支持 OTP、TOTP 或外部令牌作为后台敏感操作二次确认。
    fn confirm_reauth(
        &self,
        viewer: &Viewer,
        factor: &str,
        proof: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        async move {
            if factor == "password" {
                self.confirm_password(viewer, proof).await
            } else {
                Err(AccountError::Denied)
            }
        }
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
