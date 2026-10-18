//! 登录完成后的落点：先回到登录前要打开的站内地址，地址的租户段不是会话租户时先经账户 service 进入那个租户；
//! 没有原地址、账户只属于一个租户时直接进入它；其余回到 home。

use super::{session, Failure, FlyAccounts};
use kxed_livecell::Viewer;
use kxed_livecell_fly::account::AccountError;
use kxed_plugin_session::Session;

/// 登录页存下的原地址。签发认证记录之前读取：签发与挑战前的退出都可能清空 session，登录没成时它仍留在 session 里。
pub(super) async fn intended(session: &Session) -> Result<Option<String>, Failure> {
    Ok(session.get::<String>(session::INTENDED_KEY).await?)
}

/// 原地址只用一次，算落点之前先从 session 删除，下一次登录不再跳到这里。
pub(super) async fn landing(
    accounts: &FlyAccounts,
    session: &Session,
    intended: Option<String>,
) -> Result<String, Failure> {
    if session.remove_value(session::INTENDED_KEY).await?.is_some() {
        session.save().await?;
    }
    let Some(viewer) = accounts.current(session).await? else {
        return Ok(accounts.home(None));
    };
    let tenant = match &intended {
        Some(path) => accounts
            .tenant_in_path(path)
            .filter(|tenant| is_enterable(tenant)),
        None => sole_tenant(accounts, &viewer).await?,
    };
    let entered = match tenant {
        Some(tenant) if viewer.tenant() != Some(tenant.as_str()) => {
            match accounts.service()?.select_tenant(&viewer, &tenant).await {
                Ok(()) => {
                    let auth = &accounts.installed()?.auth;
                    auth.change_session_tenant(session, Some(tenant.clone()))
                        .await?;
                    Some(tenant)
                }
                // 原地址写的租户不是成员：照原地址打开，Panel 的结果页给出换租户的出口。
                Err(AccountError::NotMember) => None,
                Err(error) => return Err(Failure(error)),
            }
        }
        other => other,
    };
    Ok(intended.unwrap_or_else(|| accounts.home(entered.as_deref())))
}

/// 只取两个就能判定是否唯一，成员租户再多也不全量读取。
async fn sole_tenant(accounts: &FlyAccounts, viewer: &Viewer) -> Result<Option<String>, Failure> {
    let mut tenants = accounts.service()?.tenants_capped(viewer, None, 2).await?;
    Ok(match (tenants.pop(), tenants.is_empty()) {
        (Some(only), true) => Some(only.id),
        _ => None,
    })
}

/// 与切换表单同一判定：空、超长与 `.`、`..` 都不是可进入的租户。
fn is_enterable(tenant: &str) -> bool {
    !tenant.is_empty() && tenant.len() <= 256 && !matches!(tenant, "." | "..")
}
