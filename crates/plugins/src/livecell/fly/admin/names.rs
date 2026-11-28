//! 命令在读写账户库之前用的名字检查与「账户不存在」：与 `AccountAdmin` 的名字规则同一口径，失败已是带状态码的 `AppErr`。

use crate::livecell::fly::account_error::account_error_of;
use kxed_core::{AppErr, StatusCode};
use kxed_livecell::fly::account::{is_valid_account_name, is_valid_tenant_id, AccountError};

pub(in crate::livecell::fly) fn unknown_user(username: &str) -> AppErr {
    AppErr::new(
        StatusCode::NOT_FOUND,
        format!("user {username} does not exist"),
    )
}

/// 命令在读写账户库之前校验写进库的名字：租户 id、租户名与成员角色和账户名同一口径，不合规是 422。
pub(in crate::livecell::fly) fn check_names(names: &[&str]) -> Result<(), AppErr> {
    if names.iter().all(|name| is_valid_account_name(name)) {
        return Ok(());
    }
    Err(account_error_of(AccountError::InvalidName))
}

/// 租户 id 另要能作一个路径段，见 [`is_valid_tenant_id`]。
pub(in crate::livecell::fly) fn check_tenant_id(id: &str) -> Result<(), AppErr> {
    if is_valid_tenant_id(id) {
        return Ok(());
    }
    Err(account_error_of(AccountError::InvalidName))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::livecell::fly::account_error::INVALID_NAME_CODE;
    use kxed_livecell::fly::account::MAX_ACCOUNT_NAME_CHARS;

    /// 租户 id、租户名与成员角色和账户名同一口径：空串、超长、控制字符、方向控制符与零宽字符都在写库之前以 422 拒绝。
    #[test]
    fn names_written_by_the_commands_follow_the_account_name_rule() {
        check_names(&["acme", "Acme Inc.", "admin"]).expect("ordinary names pass");
        let too_long = "a".repeat(MAX_ACCOUNT_NAME_CHARS + 1);
        for rejected in [
            "",
            too_long.as_str(),
            "x\n1  root",
            "rtl\u{202E}txt",
            "admin\u{200B}",
            " acme",
        ] {
            let error = check_names(&["acme", rejected]).unwrap_err();
            assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(error.code(), Some(INVALID_NAME_CODE), "{rejected:?}");
            assert!(error.to_string().contains("tenant id"), "{error}");
        }
        check_tenant_id("acme").expect("an ordinary id passes");
        for rejected in ["a/b", ".", "..", ""] {
            let error = check_tenant_id(rejected).unwrap_err();
            assert_eq!(error.code(), Some(INVALID_NAME_CODE), "{rejected:?}");
            assert!(error.to_string().contains("slash"), "{error}");
        }
    }
}
