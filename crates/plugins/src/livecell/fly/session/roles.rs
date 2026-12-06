//! 应用登记的租户角色与运维范围：`fly member` 命令与 `FlyAdmin` 据此保住租户里的管理员并核对角色，`config check` 与 start 据此核对登记，成员页、用户管理页与 handler 的 `manager_guard` 读同一份登记。

use super::FlyAccounts;
use crate::auth::AuthKind;
use crate::livecell::fly::account_error::DENIED_CODE;
use crate::livecell::fly::{account_error_of, FlyAdmin};
use kxed_core::{AppErr, StatusCode};
use kxed_livecell::fly::account::{
    account_id, AccountError, FlyActor, ManagerGuard, Operators, TenantRole, TenantRoles,
};
use kxed_livecell::{Text, Viewer};
use std::sync::Arc;

/// 没有 `with_roles` 登记时 [`FlyAccounts::manager_guard`] 的 code。
pub(in crate::livecell::fly) const ROLES_NOT_REGISTERED_CODE: &str = "fly_roles_not_registered";

fn denied(message: &'static str) -> AppErr {
    AppErr::new(StatusCode::FORBIDDEN, message).with_code(DENIED_CODE)
}

#[derive(Clone, Default)]
pub(super) struct Registration {
    roles: Option<&'static [TenantRole]>,
    managers: Arc<[&'static str]>,
    operators: Option<Arc<Operators>>,
}

impl FlyAccounts {
    /// 登记应用的租户角色，其中至少要有一个 `TenantRole::manager`。
    /// `fly member update` 与 `remove` 缺省保住其中的管理员角色，`fly member add`、`update` 与 `FlyAdmin` 的 `add_member`、`update_member` 只收其中的角色；`members_resource` 与 `users_resource` 的 `R` 要是这一个。
    pub fn with_roles<R: TenantRoles>(mut self) -> Self {
        self.registered.roles = Some(R::ROLES);
        self.registered.managers = R::managers().into();
        self
    }

    /// 登记用户管理页的开放范围，`users_resource` 与 `tenants_resource` 读这一份；单组织写 `Operators::new(&cfg.roles)`，多租户写 `Operators::in_tenant(&cfg.tenant, &cfg.roles)`。
    /// `config check` 与 start 按 `with_roles` 登记的角色用 `Operators::check` 核对，不能用时两处给出同一条配置错误。
    pub fn with_operators(mut self, operators: Operators) -> Self {
        self.registered.operators = Some(Arc::new(operators));
        self
    }

    /// 保住 `with_roles` 登记的管理员角色的守卫，与 `fly member` 命令的缺省相同；`FlyAdmin` 改角色与移出缺省用它。
    /// 没有登记是应用接线错误，500 `fly_roles_not_registered`。
    pub fn manager_guard(&self) -> Result<ManagerGuard<'_>, AppErr> {
        ManagerGuard::keep(&self.registered.managers).ok_or_else(|| {
            AppErr::wiring("the application registers no TenantRoles; call with_roles::<R>() on FlyAccounts or on FlyAccountPlugin::seaorm(..)/database(..)")
                .with_code(ROLES_NOT_REGISTERED_CODE)
        })
    }

    /// 代登录者 `actor`（由 [`Self::actor_of`] 取得）写入的管理面：审计日志带 `actor`，成员写入按内置成员页的上限判定，其余写入要他是运维，越权是 403 `fly_account_denied`；不检查调用者能不能用这个 handler，那由 `access` 或 `require_role` 判定。没有 `with_roles` 登记时 500 `fly_roles_not_registered`。
    pub fn admin_for(&self, actor: FlyActor) -> Result<FlyAdmin<'_>, AppErr> {
        self.manager_guard()?;
        Ok(self.admin()?.acting(actor))
    }

    /// 可信 `viewer` 代登录者写入的管理面，等价于 `admin_for(actor_of(viewer).await?)`：错误先按 [`Self::actor_of`] 的表，再按 [`Self::admin_for`] 的表。
    pub async fn admin_of(&self, viewer: &Viewer) -> Result<FlyAdmin<'_>, AppErr> {
        let actor = self.actor_of(viewer).await?;
        self.admin_for(actor)
    }

    /// 可信 `viewer`（Livecell 动作里的 viewer，HTTP handler 的参数 `RequestViewer`）对应的调用者，交给 [`Self::admin_for`]。
    /// 匿名是 401 `unauthorized`；viewer 不属于账户所属 guard、subject 不是账户 id，或凭据是 abilities 不含 `*` 的 token 时是 403 `fly_account_denied`。
    pub async fn actor_of(&self, viewer: &Viewer) -> Result<FlyActor, AppErr> {
        if viewer.subject().is_none() {
            return Err(AppErr::unauthorized());
        }
        let actor = self.account_of(viewer).map_err(account_error_of)?;
        let Some(actor) = actor else {
            return Err(denied(
                "the signed-in identity is not a Fly account of this guard",
            ));
        };
        if !self
            .has_account_scope(viewer)
            .await
            .map_err(account_error_of)?
        {
            return Err(denied("the token's abilities do not include `*`, and a narrowed token carries no tenant role; sign in with a session or issue a token with the default abilities"));
        }
        Ok(FlyActor::trusted_unchecked(actor))
    }

    /// 当前租户里这个 viewer 的成员角色，每次调用都重读成员表；没选租户、不是成员、viewer 不属于账户所属 guard、凭据是收窄的 token 或 service 没有管理面时为 `None`。
    /// 业务 service 据此判定租户内的权限，`require_role` 用的 `Grants` 也来自这里。错误与 `FlyAdmin` 同一张表，handler 里直接 `?`，Store 里写 `.map_err(into_resource_error)?`。
    pub async fn member_role_of(&self, viewer: &Viewer) -> Result<Option<String>, AppErr> {
        self.viewer_role(viewer).await.map_err(account_error_of)
    }

    async fn viewer_role(&self, viewer: &Viewer) -> Result<Option<String>, AccountError> {
        let user = self.account_of(viewer)?;
        if user.is_none() || !self.has_account_scope(viewer).await? {
            return Ok(None);
        }
        self.role_in(user, viewer.tenant()).await
    }

    /// AUTH 的 token 范围：abilities 不含 `*` 的 token 只带被覆盖的权限、不带角色，成员角色与代登录者写入都不对它成立。
    /// 没有认证记录的身份（JWT）是账户范围；记录已失效是 `SignedOut`。
    async fn has_account_scope(&self, viewer: &Viewer) -> Result<bool, AccountError> {
        let Some(session) = viewer.auth_session() else {
            return Ok(true);
        };
        let auth = &self.installed()?.auth;
        let record = auth.session(session).await.map_err(super::auth_error)?;
        let record = record.ok_or(AccountError::SignedOut)?;
        Ok(record.kind == AuthKind::Session
            || record.abilities.iter().any(|ability| ability == "*"))
    }

    /// 两套账户表的 id 都是整数，别的 guard 下同一个数字是另一个人：只认账户所属 guard 的 viewer。
    pub(super) fn account_of(&self, viewer: &Viewer) -> Result<Option<i64>, AccountError> {
        let Some(user) = viewer.subject().and_then(account_id) else {
            return Ok(None);
        };
        let own = match self.guard() {
            Some(guard) => viewer.guard() == Some(guard.as_str()),
            None => viewer.guard() == Some(self.installed()?.auth.guard().as_str()),
        };
        Ok(own.then_some(user))
    }

    /// `with_operators` 登记的运维范围；没有登记时为 `None`。自己组合守卫时交给 `ManagerGuard::with_operators_in`。
    pub fn operators(&self) -> Option<&Operators> {
        self.registered.operators.as_deref()
    }

    /// 登记的管理员角色；没有 `with_roles` 时为 `None`。
    pub(in crate::livecell::fly) fn manager_roles(&self) -> Option<&[&'static str]> {
        self.registered.roles.map(|_| &*self.registered.managers)
    }

    pub(in crate::livecell::fly) fn registered_roles(&self) -> Option<&'static [TenantRole]> {
        self.registered.roles
    }

    /// 菜单头上角色的称呼：先找 `with_roles` 登记的租户角色，再找 `with_operators` 登记的运维角色。
    pub(super) fn registered_role_label(&self, role: &str) -> Option<Text> {
        let mut tenant = self.registered.roles.into_iter().flatten();
        match tenant.find(|known| known.name() == role) {
            Some(known) => known.label_text().cloned(),
            None => self.operators()?.role_label(role).cloned(),
        }
    }

    /// 在租户 `tenant` 里能给的角色：登记的租户角色，运维租户里另加运维角色；没有 `with_roles` 时不限，为 `None`。
    fn grantable_roles(&self, tenant: &str) -> Option<Vec<String>> {
        let roles = self
            .registered
            .roles?
            .iter()
            .map(|role| role.name().to_owned());
        let operators = self.operators();
        let operators = operators.filter(|operators| operators.tenant == tenant);
        let extra = operators.map(|operators| operators.roles.clone());
        Some(roles.chain(extra.into_iter().flatten()).collect())
    }

    /// `role` 不是 `tenant` 里能给的角色时返回可选的角色；命令以 64 结束，`FlyAdmin` 报 422，写错大小写不会静默生成一个没有权限的角色。
    pub(in crate::livecell::fly) fn role_choices_rejecting(
        &self,
        tenant: &str,
        role: &str,
    ) -> Option<Vec<String>> {
        let allowed = self.grantable_roles(tenant)?;
        (!allowed.iter().any(|name| name == role)).then_some(allowed)
    }

    /// 预检与 start 同一个判定：核对外部登录路径、API Token 能力目录与租户角色；没有 `with_operators` 时不涉及用户管理页，不再往下查。
    pub(in crate::livecell::fly) fn check_registration(&self) -> Result<(), String> {
        self.check_external_login()?;
        if let Some(catalog) = self.api_tokens_catalog() {
            kxed_livecell::fly::account::validate_ability_catalog(catalog)?;
        }
        if let Some(roles) = self.registered.roles {
            if self.registered.managers.is_empty() {
                let names: Vec<&str> = roles.iter().map(TenantRole::name).collect();
                return Err(format!("FlyAccounts::with_roles::<R>() names no manager role among [{}]; declare the roles that manage members with TenantRole::manager", names.join(", ")));
            }
        }
        let Some(operators) = self.operators() else {
            return Ok(());
        };
        let Some(roles) = self.registered.roles else {
            return Err("FlyAccounts::with_operators needs with_roles::<R>(): operator roles must not be tenant roles, and the check needs them".to_owned());
        };
        operators
            .check(roles)
            .map_err(|error| format!("Fly users page: {error}"))
    }
}
