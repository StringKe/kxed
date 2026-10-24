//! 全站用户管理页：列表、按用户名开头搜索、开户、开通租户、停用与启用、重置密码、清除两步验证和删除。这些操作对账户所在的全部租户
//! 都生效，所以只对运维租户里持有运维角色的调用者开放，租户管理员管自己的成员用 [`super::MembersResource`]。

mod impersonation;
mod presentation;
mod provision;

use super::recent::Recent;
use super::roles::{Operators, OperatorsError, TenantRoles};
use super::{
    admin_log, after, denied, id_cursor, input_failure, page, write_failure, Accounts, Cursor, Read,
};
use crate::account::{AccountError, AccountRecord, NewAccount, SharedAccountService};
use crate::i18n::text;
use crate::{
    ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceOperation,
};
use kxed_livecell_sdui::{
    cell_text, ComponentFuture, Infolist, Link, PageLanguage, RecordPage, Schema, Table,
    TableQuery, TableState, Viewer,
};
use presentation::{CONFIRMED, DELETE, DISABLE, ENABLE, RESET_PASSWORD, RESET_TWO_FACTOR};
use serde_json::Value;
use std::future::Future;
use std::marker::PhantomData;
use std::sync::Arc;

type Revoker = Arc<dyn Fn(i64) -> ComponentFuture<'static, ()> + Send + Sync>;

const SOURCE: &str = "users_page";

/// 搜索时按用户名翻页，游标是这一页最后一个用户名。
fn username_cursor(_: i64, row: &Value) -> String {
    cell_text(row.get("username"))
}

/// `R` 是应用的租户角色：「开通租户」把指定账户设为新租户里 `R` 的第一个管理员角色。
/// service、guard、撤销与开放范围用 `FlyAccounts::users_resource` 给出的那一份。
pub struct UsersResource<R> {
    accounts: Accounts,
    operators: Arc<Operators>,
    rows: Recent<i64, Option<AccountRecord>>,
    revoke: Revoker,
    impersonate: Option<Arc<str>>,
    roles: PhantomData<fn() -> R>,
}

impl<R> Clone for UsersResource<R> {
    fn clone(&self) -> Self {
        Self {
            accounts: self.accounts.clone(),
            operators: self.operators.clone(),
            rows: self.rows.clone(),
            revoke: self.revoke.clone(),
            impersonate: self.impersonate.clone(),
            roles: PhantomData,
        }
    }
}

impl<R: TenantRoles> UsersResource<R> {
    /// 调用者当前所在的租户是 `operators.tenant`、且在其中的角色属于 `operators.roles` 时才能打开这一页，其他人在导航里看不到它。
    /// 删除提交之后调用 `revoke_sessions(user)` 立即撤销这个账户的全部认证记录，与 `fly user delete` 相同；撤销是必传参数，
    /// 两条构造路径删除后的结局一样。`operators` 不能用时返回 [`OperatorsError`]，页面不会建成一个对谁都隐藏或可被租户管理员授予的样子。
    pub fn new<F>(
        service: SharedAccountService,
        guard: impl AsRef<str>,
        operators: Operators,
        revoke_sessions: impl Fn(i64) -> F + Send + Sync + 'static,
    ) -> Result<Self, OperatorsError>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        Ok(Self {
            accounts: Accounts::new(service, guard.as_ref()),
            operators: operators.shared::<R>()?,
            rows: Recent::default(),
            revoke: Arc::new(move |user| -> ComponentFuture<'static, ()> {
                Box::pin(revoke_sessions(user))
            }),
            impersonate: None,
            roles: PhantomData,
        })
    }

    /// 返回调用者的账户 id；角色被撤销后，最迟在近期读数过期后页面不再显示，写入则立即被拒。
    async fn operator(&self, viewer: &Viewer, read: Read) -> Result<Option<i64>, ResourceError> {
        let tenant = self.operators.tenant.as_str();
        let in_tenant = viewer.tenant() == Some(tenant);
        let Some(actor) = self.accounts.actor(viewer).filter(|_| in_tenant) else {
            return Ok(None);
        };
        let role = self.accounts.find_role(actor, tenant, read).await?;
        let is_operator = role.is_some_and(|role| self.operators.roles.contains(&role));
        Ok(is_operator.then_some(actor))
    }

    async fn require_operator(&self, viewer: &Viewer, read: Read) -> Result<i64, ResourceError> {
        self.operator(viewer, read).await?.ok_or_else(denied)
    }

    async fn account(&self, id: i64, read: Read) -> Result<AccountRecord, ResourceError> {
        let recent = match read {
            Read::Recent => self.rows.get(&id),
            Read::Fresh => None,
        };
        let found = match recent {
            Some(found) => found,
            None => {
                let found = self.accounts.admin()?.find_by_id(id).await?;
                self.rows.put(id, found.clone());
                found
            }
        };
        found.ok_or_else(|| AccountError::NotFound.into())
    }

    /// 停用只给启用中的账户，启用只给停用的账户，清除两步验证只给启用了它的账户；调用者自己的账户在个人账户页改，这里不给任何动作。
    async fn allows(
        &self,
        actor: i64,
        action: &str,
        id: i64,
        read: Read,
    ) -> Result<bool, ResourceError> {
        if id == actor {
            return Ok(false);
        }
        let account = self.account(id, read).await?;
        Ok(match action {
            DISABLE => !account.disabled,
            ENABLE => account.disabled,
            RESET_TWO_FACTOR => account.totp_enabled,
            RESET_PASSWORD | DELETE => true,
            _ => false,
        })
    }

    /// 返回审计事件的动作名，见 `admin_log`。
    async fn apply(
        &self,
        action: &str,
        id: i64,
        data: &Value,
    ) -> Result<&'static str, ResourceError> {
        let admin = self.accounts.admin()?;
        match action {
            RESET_PASSWORD => {
                let password = cell_text(data.get("password"));
                let reset = admin.set_password(id, &password).await;
                reset.map_err(|error| input_failure(error, "password"))?;
                Ok("user.password")
            }
            RESET_TWO_FACTOR => {
                admin.reset_totp(id).await?;
                Ok("totp.reset")
            }
            DELETE => {
                admin.delete_user(id).await.map_err(write_failure)?;
                (self.revoke)(id).await;
                Ok("user.delete")
            }
            DISABLE => {
                admin.set_disabled(id, true).await?;
                Ok("user.disable")
            }
            _ => {
                admin.set_disabled(id, false).await?;
                Ok("user.enable")
            }
        }
    }
}

impl<R: TenantRoles> ResourceContract for UsersResource<R> {
    type Record = Value;
    type Id = i64;

    fn label() -> String {
        "User".to_owned()
    }

    fn plural_label() -> String {
        "Users".to_owned()
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        text(page, "fly-users-label", &[])
    }

    fn localized_plural_label(page: &impl PageLanguage) -> String {
        text(page, "fly-users-plural-label", &[])
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("username"))
    }

    fn table(state: &TableState) -> Table {
        presentation::table(state)
    }

    fn row_links() -> Vec<Link> {
        vec![presentation::impersonate()]
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new().cursor_pagination()
    }

    fn form() -> Schema {
        presentation::form()
    }

    fn infolist(record: &Value) -> Infolist {
        presentation::infolist(record)
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    /// 删除是带密码确认的动作，不经列表与详情页的删除操作。
    async fn access(
        &self,
        viewer: &Viewer,
        id: Option<&i64>,
    ) -> Result<ResourceAccess, ResourceError> {
        if self.operator(viewer, Read::Recent).await?.is_none() {
            return Ok(ResourceAccess::none());
        }
        let Some(id) = id else {
            return Ok(ResourceAccess::none()
                .allow(ResourceOperation::List)
                .allow(ResourceOperation::Create));
        };
        self.account(*id, Read::Recent).await?;
        Ok(ResourceAccess::none().allow(ResourceOperation::View))
    }

    /// 搜索框里的文字按用户名前缀筛选，与 `fly user list --prefix` 同一规则，按用户名翻页，游标是上一页最后一个用户名；
    /// 不搜索时按 id 翻页。列出的行记进近期读数。
    async fn list(&self, viewer: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let actor = self.require_operator(viewer, Read::Recent).await?;
        let limit = u64::from(query.per_page()) + 1;
        let admin = self.accounts.admin()?;
        let prefix = query.search().trim();
        let (rows, cursor) = match prefix.is_empty() {
            true => (
                admin.list_users(after(query)?, limit).await?,
                id_cursor as Cursor,
            ),
            false => {
                let rows = admin.list_users_by_prefix(prefix, query.cursor(), limit);
                (rows.await?, username_cursor as Cursor)
            }
        };
        let operators = self.operator_ids().await?;
        let rows = rows
            .into_iter()
            .map(|account| {
                let row = (account.id, self.value(&account, actor, &operators));
                self.rows.put(account.id, Some(account));
                row
            })
            .collect();
        Ok(page(rows, query.per_page(), cursor))
    }

    async fn find(&self, viewer: &Viewer, id: &i64) -> Result<Value, ResourceError> {
        let actor = self.require_operator(viewer, Read::Recent).await?;
        let operators = self.operator_ids().await?;
        let account = self.account(*id, Read::Recent).await?;
        Ok(self.value(&account, actor, &operators))
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<i64, ResourceError> {
        let actor = self.require_operator(viewer, Read::Fresh).await?;
        let username = cell_text(data.get("username")).trim().to_owned();
        let display_name = cell_text(data.get("display_name")).trim().to_owned();
        let password = cell_text(data.get("password"));
        let account = NewAccount {
            username: &username,
            display_name: Some(display_name.as_str())
                .filter(|name| !name.is_empty())
                .unwrap_or(&username),
            password: &password,
        };
        let created = self.accounts.admin()?.create_user(account).await;
        let user = created.map_err(|error| match error {
            AccountError::PasswordRejected => input_failure(error, "password"),
            other => input_failure(other, "username"),
        })?;
        let by = admin_log::impersonator_of(viewer);
        admin_log::record(SOURCE, actor, by, "user.create", user, None, None);
        Ok(user)
    }

    fn actions() -> Vec<ResourceAction> {
        presentation::actions()
    }

    async fn authorize_action(
        &self,
        viewer: &Viewer,
        action: &str,
        id: Option<&i64>,
    ) -> Result<bool, ResourceError> {
        let Some(actor) = self.operator(viewer, Read::Recent).await? else {
            return Ok(false);
        };
        match id {
            Some(id) => self.allows(actor, action, *id, Read::Recent).await,
            None => Ok(action == presentation::PROVISION && provision::role::<R>().is_some()),
        }
    }

    /// 写入前重读调用者与目标账户；停用、重置密码、清除两步验证与删除另要调用者在弹窗里输入自己的密码。
    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<i64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        let actor = self.require_operator(viewer, Read::Fresh).await?;
        let by = admin_log::impersonator_of(viewer);
        let id = match target {
            ActionTarget::Page if action == presentation::PROVISION => {
                let (tenant, user) = provision::run::<R>(&self.accounts, data).await?;
                let (tenant, role) = (Some(tenant.as_str()), provision::role::<R>());
                admin_log::record(SOURCE, actor, by, "tenant.provision", user, tenant, role);
                return Ok(());
            }
            ActionTarget::Record(id) => *id,
            _ => return Err(denied()),
        };
        if !self.allows(actor, action, id, Read::Fresh).await? {
            return Err(denied());
        }
        if CONFIRMED.contains(&action) {
            self.accounts.confirm(viewer, data).await?;
        }
        let applied = self.apply(action, id, data).await;
        self.rows.forget(&id);
        admin_log::record(SOURCE, actor, by, applied?, id, None, None);
        Ok(())
    }
}
