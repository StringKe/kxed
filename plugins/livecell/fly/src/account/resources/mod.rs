//! 内置的账户页与成员页，数据经 `AccountAdmin` 读写。每次 mount、事件与取数都按可信 `Viewer` 重读调用者的角色，
//! 按钮是否出现只是呈现，不替代这里的判定；调用者不能停用、重置或移出自己，后台因此不会把最后一个管理员锁在门外。

mod accounts;
mod members;

pub use accounts::AccountsResource;
pub use members::MembersResource;

use super::{AccountAdminRef, AccountError, SharedAccountService};
use crate::i18n::{builtin, msg};
use crate::{ResourceError, ResourceErrorKind};
use kxed_livecell_sdui::{BadgeColumn, ClosureCtx, Color, Record, RecordPage, TableQuery, Viewer};
use serde_json::Value;

/// 调用者的账户 id 取自认证 session 的 subject；不是数字的 subject 不属于这套账户。
fn caller(viewer: &Viewer) -> Option<i64> {
    viewer.subject()?.parse().ok()
}

/// service 没有管理面是应用接线错误，页面只显示通用失败；`FlyAccounts::admin` 在命令与 handler 里报出原因。
fn admin(service: &SharedAccountService) -> Result<AccountAdminRef<'_>, ResourceError> {
    service
        .admin_ref()
        .ok_or_else(|| ResourceError::operation(ResourceErrorKind::Failed))
}

/// 游标是上一页最后一个账户 id 的十进制文本。管理面只能按 id 向后翻，所以没有上一页游标。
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

/// 多取的那一行只用来判断后面还有没有，不进这一页。
fn page(mut rows: Vec<(i64, Value)>, per_page: u32) -> RecordPage {
    let limit = per_page as usize;
    let more = rows.len() > limit;
    rows.truncate(limit);
    let next = rows.last().filter(|_| more).map(|(id, _)| id.to_string());
    let records = rows
        .into_iter()
        .map(|(id, value)| Record::new(id.to_string(), value));
    RecordPage::new(records).with_cursors(None, next)
}

/// 输入引起的失败带账户自己的文案并落到字段上，其余按 `From<AccountError>` 的种类显示通用文案。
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

/// 列表与详情共用的状态列：停用的账户标红，取值是记录里的 `disabled`。
fn status_column() -> BadgeColumn {
    BadgeColumn::make("disabled")
        .label(msg("fly-accounts-status"))
        .format_state_using(|ctx: &ClosureCtx<'_>| builtin().text(ctx, status_key(ctx)))
        .color_for("true", Color::Danger)
        .color_for("false", Color::Success)
}

fn status_key(ctx: &ClosureCtx<'_>) -> &'static str {
    match ctx.get("disabled") {
        Some(Value::Bool(true)) => "fly-accounts-disabled",
        _ => "fly-accounts-active",
    }
}
