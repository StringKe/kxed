//! 登录完成后的落点：先回到登录前要打开的站内地址，地址的租户段不是会话租户时先经账户 service 进入那个租户；原地址不带租户段或没有原地址、账户只属于一个租户时直接进入它；其余回到 home。

use super::{Failure, FlyAccounts};
use crate::session::Session;
use kxed_livecell::Viewer;
use kxed_livecell::fly::account::AccountError;

/// `intended` 是认证层在登录页 GET 上存下、登录后由 `take_intended` 取出的原地址，已从 session 删除，只用这一次。
pub(in crate::livecell::fly::http) async fn landing(
    accounts: &FlyAccounts,
    session: &Session,
    intended: Option<String>,
) -> Result<String, Failure> {
    if accounts.current(session).await?.is_none() {
        return Ok(accounts.home(None));
    }
    let entered = ensure_session_tenant(accounts, session, intended.as_deref()).await?;
    let Some(viewer) = accounts.current(session).await? else {
        return Ok(accounts.home(None));
    };
    if let Some(required) = accounts.pending_compliance_redirect(&viewer).await? {
        if let Some(safe) = intended
            .as_deref()
            .and_then(|raw| accounts.return_path(raw))
        {
            let _ = session
                .insert(crate::livecell::fly::session::COMPLIANCE_NEXT_KEY, safe)
                .await;
            let _ = session.save().await;
        }
        return Ok(required);
    }
    Ok(intended.unwrap_or_else(|| accounts.home(entered.as_deref())))
}

/// 为已建立登录的会话确定当前租户：若路径带可进入的租户段则优先进入，否则账户仅属于单一租户时自动进入该租户，并写回 session。
pub(in crate::livecell::fly::http) async fn ensure_session_tenant(
    accounts: &FlyAccounts,
    session: &Session,
    path_hint: Option<&str>,
) -> Result<Option<String>, Failure> {
    let Some(viewer) = accounts.current(session).await? else {
        return Ok(None);
    };
    let named = path_hint
        .and_then(|path| accounts.tenant_in_path(path))
        .filter(|tenant| is_enterable(tenant));
    let tenant = match named {
        Some(tenant) => Some(tenant),
        None => auto_tenant(accounts, &viewer).await?,
    };
    match tenant {
        Some(tenant) if viewer.tenant() != Some(tenant.as_str()) => {
            match accounts.service()?.select_tenant(&viewer, &tenant).await {
                Ok(()) => {
                    let auth = &accounts.installed()?.auth;
                    let info = auth
                        .change_session_tenant(session, Some(tenant.clone()))
                        .await?;
                    accounts.rebind_reauth_completed(session, &info.id).await;
                    Ok(Some(tenant))
                }
                // 原地址写的租户不是成员：照原地址打开，Panel 的结果页给出换租户的出口。
                Err(AccountError::NotMember) => Ok(None),
                Err(error) => Err(Failure(error)),
            }
        }
        other => Ok(other),
    }
}

/// 从站内相对路径或绝对 HTTP(S) URL 中提取路径段，供 `tenant_in_path` 识别。
pub(in crate::livecell::fly::http) fn url_path(raw: &str) -> Option<&str> {
    if raw.starts_with('/') {
        return Some(raw);
    }
    let rest = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))?;
    rest.find('/').map(|idx| &rest[idx..])
}

/// 校验并解析 SSO `next` 目标：当 `cookie_domain` 为空（host-only）且跨 Host 时尝试同 Host 改写，
/// 不可改写时返回 `None` 交由调用方降级回 Hub 默认落点。
pub(in crate::livecell::fly::http) fn resolve_sso_next(
    accounts: &FlyAccounts,
    raw: &str,
    headers: &kxed_core::http::HeaderMap,
) -> Option<String> {
    let sso = accounts.effective_sso();
    if !sso.enabled {
        return None;
    }
    let routes = accounts.account_routes();
    let valid = sso.validate_next(raw, &routes)?;
    sso.resolve_host_only_next(&valid, headers, &routes)
}

/// 账户所属 guard 的登录页存下的原地址，取出即删除；另一个 guard 的登录页存下的地址不在这里取出。
pub(in crate::livecell::fly::http) async fn take_intended(
    accounts: &FlyAccounts,
    session: &Session,
) -> Result<Option<String>, Failure> {
    let auth = &accounts.installed()?.auth;
    Ok(auth.take_intended(session).await?)
}

/// 自动绑定租户：单租户模式优先选 `default`（若是成员），否则选首个成员租户；多租户模式下仅当成员租户唯一时自动进入。
async fn auto_tenant(accounts: &FlyAccounts, viewer: &Viewer) -> Result<Option<String>, Failure> {
    let service = accounts.service()?;
    if accounts.tenancy().is_single() {
        if let Some(default) = service.find_member_tenant(viewer, "default").await? {
            return Ok(Some(default.id));
        }
        return Ok(service
            .tenants_capped(viewer, None, 1)
            .await?
            .into_iter()
            .next()
            .map(|tenant| tenant.id));
    }
    let mut tenants = service.tenants_capped(viewer, None, 2).await?;
    Ok(match (tenants.pop(), tenants.is_empty()) {
        (Some(only), true) => Some(only.id),
        _ => None,
    })
}

/// 与切换表单同一判定：空、超长与 `.`、`..` 都不是可进入的租户。
fn is_enterable(tenant: &str) -> bool {
    !tenant.is_empty() && tenant.len() <= 256 && !matches!(tenant, "." | "..")
}
