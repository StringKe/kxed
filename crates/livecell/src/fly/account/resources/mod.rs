//! 内置的成员页与用户管理页，数据经 `AccountAdmin` 读写，判定按可信 `Viewer` 做。
//! 显示什么可以复用 `recent::REUSE` 内的读数，写入前重读调用者的角色与目标行；调用者不能对自己降级、移出、停用或删除，租户里最后一个管理员由 `update_member` 与 `remove_member` 在事务里保住。

mod admin_log;
mod members;
mod recent;
mod roles;
mod tenants;
mod users;

pub use members::MembersResource;
pub use roles::{Operators, OperatorsError, TenantRole, TenantRoles};
pub use tenants::TenantsResource;
pub use users::UsersResource;

use super::{AccountAdminRef, AccountError, SharedAccountService};
use crate::fly::i18n::{builtin, msg};
use crate::fly::{ResourceError, ResourceErrorKind};
use crate::sdui::{
    cell_text, BadgeColumn, ClosureCtx, Color, Record, RecordPage, Rule, TableQuery, TextColumn,
    TextEntry, TextInput, Viewer,
};
use recent::Recent;
use serde_json::Value;
use std::sync::Arc;

/// 停用、重置密码、清除两步验证与删除的弹窗里，调用者输入自己密码的字段。
const CURRENT_PASSWORD: &str = "current_password";

/// 读调用者的角色：显示与列表复用近期读数，写入前重读。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Read {
    Recent,
    Fresh,
}

/// 两个 Resource 共用的账户 service、guard 与调用者角色的近期读数。
#[derive(Clone)]
struct Accounts {
    service: SharedAccountService,
    guard: Arc<str>,
    roles: Recent<(i64, String), Option<String>>,
}

impl Accounts {
    fn new(service: SharedAccountService, guard: &str) -> Self {
        Self {
            service,
            guard: Arc::from(guard),
            roles: Recent::default(),
        }
    }

    /// 账户 id 取自认证 session 的 subject。两套账户表的 id 都是整数，guard 不是这套账户的 guard 时同一个数字是另一个人，不认。
    fn actor(&self, viewer: &Viewer) -> Option<i64> {
        if viewer.guard() != Some(&*self.guard) {
            return None;
        }
        viewer.subject().and_then(super::account_id)
    }

    /// service 没有管理面是应用接线错误，页面只显示通用失败；`FlyAccounts::admin` 在命令与 handler 里报出原因。
    fn admin(&self) -> Result<AccountAdminRef<'_>, ResourceError> {
        self.service
            .admin_ref()
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::Failed))
    }

    async fn find_role(
        &self,
        actor: i64,
        tenant: &str,
        read: Read,
    ) -> Result<Option<String>, ResourceError> {
        let key = (actor, tenant.to_owned());
        if read == Read::Recent {
            if let Some(role) = self.roles.get(&key) {
                return Ok(role);
            }
        }
        let role = self.admin()?.find_role_in_tenant(actor, tenant).await?;
        self.roles.put(key, role.clone());
        Ok(role)
    }

    /// 与改密、启用两步验证同一套复核与失败计数；Livecell 事件不经 HTTP 路由，挂不上 `require_recent_auth`，所以每次在弹窗里输入。
    async fn confirm(&self, viewer: &Viewer, data: &Value) -> Result<(), ResourceError> {
        let password = cell_text(data.get(CURRENT_PASSWORD));
        let confirmed = self
            .service
            .confirm_reauth(viewer, "password", &password)
            .await;
        confirmed.map_err(|error| match error {
            AccountError::InvalidCredentials => ResourceError::builtin(
                ResourceErrorKind::Invalid,
                "fly-users-current-password-wrong",
            )
            .on_field(CURRENT_PASSWORD),
            AccountError::RateLimited => {
                ResourceError::builtin(ResourceErrorKind::Failed, error.message_key())
            }
            other => other.into(),
        })
    }
}

/// 按 id 翻页时游标是上一页最后一个账户 id 的十进制文本。管理面只能向后翻，所以没有上一页游标。
fn after(query: &TableQuery) -> Result<Option<i64>, ResourceError> {
    query
        .cursor()
        .map(|token| {
            token
                .parse::<i64>()
                .map_err(|_| ResourceError::operation(ResourceErrorKind::Invalid))
        })
        .transpose()
}

/// 从一页最后一行（账户 id 与记录投影）取下一页的游标。
type Cursor = fn(i64, &Value) -> String;

fn id_cursor(id: i64, _: &Value) -> String {
    id.to_string()
}

/// 多取的那一行只用来判断后面还有没有，不进这一页。
fn page(mut rows: Vec<(i64, Value)>, per_page: u32, cursor: Cursor) -> RecordPage {
    let limit = per_page as usize;
    let more = rows.len() > limit;
    rows.truncate(limit);
    let next = rows
        .last()
        .filter(|_| more)
        .map(|(id, value)| cursor(*id, value));
    let records = rows
        .into_iter()
        .map(|(id, value)| Record::new(id.to_string(), value));
    RecordPage::new(records).with_cursors(None, next)
}

/// 输入引起的失败带账户自己的文案并指明字段，页面把它显示在那个字段下面；其余按 `From<AccountError>` 的种类显示通用文案。
fn input_failure(error: AccountError, field: &str) -> ResourceError {
    match error {
        AccountError::UsernameTaken
        | AccountError::PasswordRejected
        | AccountError::InvalidName => {
            let kind = ResourceError::from(error).kind();
            ResourceError::builtin(kind, error.message_key()).on_field(field)
        }
        other => other.into(),
    }
}

/// 业务表经外键引用账户时删除被拒，用账户自己的文案说明要先处理引用行。
fn write_failure(error: AccountError) -> ResourceError {
    match error {
        AccountError::Referenced => {
            ResourceError::builtin(ResourceErrorKind::Conflict, error.message_key())
        }
        other => other.into(),
    }
}

fn denied() -> ResourceError {
    ResourceError::operation(ResourceErrorKind::Denied)
}

fn current_password_field() -> TextInput {
    TextInput::make(CURRENT_PASSWORD)
        .label(msg("fly-users-current-password"))
        .helper_text(msg("fly-users-current-password-hint"))
        .password()
        .autocomplete("current-password")
        .rule(Rule::required())
}

/// 调用者自己那一行在用户名后标出「（你）」，列表里没有操作按钮的原因一眼可见。
fn username_text(ctx: &ClosureCtx<'_>) -> String {
    let name = cell_text(ctx.get("username"));
    match ctx.get("you") {
        Some(Value::Bool(true)) => {
            builtin().text_with(ctx, "fly-users-you", &[("name", name.into())])
        }
        _ => name,
    }
}

fn username_column() -> TextColumn {
    TextColumn::make("username")
        .label(msg("fly-users-username"))
        .format_state_using(username_text)
        .nowrap()
}

fn username_entry() -> TextEntry {
    TextEntry::make("username")
        .label(msg("fly-users-username"))
        .format_state_using(username_text)
}

/// 列表与详情共用的状态列：停用的账户标红，取值是记录里的 `disabled`。
fn status_column() -> BadgeColumn {
    BadgeColumn::make("disabled")
        .label(msg("fly-users-status"))
        .format_state_using(status_text)
        .color_for("true", Color::Danger)
        .color_for("false", Color::Success)
}

fn status_entry() -> TextEntry {
    TextEntry::make("disabled")
        .label(msg("fly-users-status"))
        .format_state_using(status_text)
        .badge()
}

fn status_text(ctx: &ClosureCtx<'_>) -> String {
    let key = match ctx.get("disabled") {
        Some(Value::Bool(true)) => "fly-users-disabled",
        _ => "fly-users-active",
    };
    builtin().text(ctx, key)
}
