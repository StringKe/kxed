use crate::auth::RevokeScope;
use crate::livecell::fly::FlyAccounts;
use crate::livecell::fly::http::actions::{attach_cookie, redirect_to};
use crate::livecell::fly::http::profile::recovery::store_recovery_codes_flash;
use crate::livecell::fly::http::{Failure, session};
use crate::session::Session;
use kxed_core::http::HeaderValue;
use kxed_core::http::response::Response;
use kxed_livecell::Viewer;
use kxed_livecell::fly::account::{AccountError, AccountPrincipal, account_id};

/// 凭据变更已提交，新安全戳让此前签发的 session 验证失败（plugins/auth/docs/AUTH.md 撤销合同）：撤销与登出只是清理，失败记日志后仍按成功转登录页，否则用户会以为改动没有生效。
/// `notice` 是登录页显示一次的结果文案 key，写进退出后的 session。
pub(in crate::livecell::fly::http) async fn revoke(
    accounts: &FlyAccounts,
    session: &Session,
    viewer: &Viewer,
    notice: &'static str,
) -> Result<Response, Failure> {
    let subject = viewer.subject().ok_or(Failure(AccountError::Denied))?;
    let auth = &accounts.installed()?.auth;
    if let Err(error) = auth.revoke(subject, RevokeScope::All).await {
        tracing::warn!(target: "kxed::livecell", %error, "Fly credential change committed but revoking the other sessions failed");
    }
    if let Err(error) = auth.logout(session).await {
        tracing::warn!(target: "kxed::livecell", %error, "Fly credential change committed but signing out the current session failed");
    }
    let now = crate::livecell::fly::sso_stateless::now_unix().unwrap_or(i64::MAX);
    accounts.notify_sso_user_revoked(subject, now);
    let clear = accounts.clear_stateless_cookie(Some(viewer));
    Ok(attach_cookie(
        signed_out(accounts, session, notice).await?,
        clear,
    ))
}

/// 退出已清空 session，内置登录模式下把结果提示写进新的匿名 session 供登录页读出后删除。
pub(in crate::livecell::fly::http) async fn signed_out(
    accounts: &FlyAccounts,
    session: &Session,
    notice: &'static str,
) -> Result<Response, Failure> {
    if !accounts.uses_external_login() {
        session.insert(session::NOTICE_KEY, notice).await?;
        session.save().await?;
    }
    Ok(redirect_to(&accounts.login_path()))
}

/// 确认启用 TOTP 后撤销所有旧会话并用新安全戳原地续签当前浏览器会话，使 303 跳转回 `/account/profile` 后立即可一次性展示恢复码；
/// 若服务未提供新安全戳或会话存储临时故障，则退回清退并跳转登录页，保证已提交的 TOTP 启用不丢失。
pub(super) async fn confirm_and_refresh(
    accounts: &FlyAccounts,
    session: &Session,
    viewer: &Viewer,
    recovery_codes: Vec<String>,
) -> Result<Response, Failure> {
    let subject = viewer.subject().ok_or(Failure(AccountError::Denied))?;
    let Some((_refreshed, sso_cookie)) = refresh_current_session(
        accounts,
        session,
        viewer,
        vec!["pwd".to_owned(), "otp".to_owned()],
        None,
    )
    .await?
    else {
        return revoke(
            accounts,
            session,
            viewer,
            "fly-account-totp-enabled-relogin",
        )
        .await;
    };
    store_recovery_codes_flash(session, subject, recovery_codes).await?;
    session
        .insert(session::NOTICE_KEY, "fly-account-totp-enabled")
        .await?;
    session.save().await?;
    Ok(attach_cookie(
        redirect_to(&accounts.path("profile")),
        sso_cookie,
    ))
}

/// 安全戳轮换后撤销其余会话并原地重签当前浏览器会话，保留 remember/ip/user_agent/tenant 与待回跳目标。
/// 返回新签发的 `Viewer` 与无状态 SSO Cookie（签发时刻晚于吊销水位，同一秒内也不被判吊销）；
/// 若无法获取最新安全戳或重签失败，返回 `Ok(None)`。
pub(in crate::livecell::fly::http) async fn refresh_current_session(
    accounts: &FlyAccounts,
    session: &Session,
    viewer: &Viewer,
    amr: Vec<String>,
    compliance_next: Option<&str>,
) -> Result<Option<(Viewer, Option<HeaderValue>)>, Failure> {
    let subject = viewer.subject().ok_or(Failure(AccountError::Denied))?;
    let Some(principal) = resolve_fresh_principal(accounts, viewer, subject).await else {
        return Ok(None);
    };
    let auth = &accounts.installed()?.auth;
    // 凭据刚变更已轮换安全戳，用 load_record 读取当前已验会话元数据（保留 remember/ip/ua/amr）。
    let current_meta = match viewer.auth_session() {
        Some(id) => auth
            .load_record(id)
            .await
            .ok()
            .flatten()
            .filter(|record| record.principal.subject == subject)
            .map(|record| record.info),
        None => None,
    };
    let remember = current_meta.as_ref().is_some_and(|info| info.remember);
    let ip = current_meta.as_ref().and_then(|info| info.ip);
    let user_agent = current_meta
        .as_ref()
        .and_then(|info| info.user_agent.clone());
    let mut merged_amr = amr;
    if let Some(meta) = &current_meta {
        for method in &meta.amr {
            if !merged_amr.iter().any(|existing| existing == method) {
                merged_amr.push(method.clone());
            }
        }
    }
    let tenant = viewer.tenant().map(str::to_owned);
    if let Err(error) = auth.revoke(subject, RevokeScope::All).await {
        tracing::warn!(target: "kxed::livecell", %error, "Fly credential change committed but revoking previous sessions failed");
    }
    let revoked_before = crate::livecell::fly::sso_stateless::now_unix().unwrap_or(0);
    accounts.notify_sso_user_revoked(subject, revoked_before);
    if let Err(error) = accounts
        .establish_with_context(
            session,
            principal,
            session::EstablishContext {
                amr: merged_amr,
                remember,
                ip,
                user_agent,
                reauth_hint: false,
            },
        )
        .await
    {
        tracing::warn!(target: "kxed::livecell", %error, "Fly credential change committed but refreshing current session failed");
        return Ok(None);
    }
    if let Some(tenant) = tenant {
        let _ = auth.change_session_tenant(session, Some(tenant)).await;
    }
    if let Some(next) = compliance_next {
        let _ = session
            .insert(session::COMPLIANCE_NEXT_KEY, next.to_owned())
            .await;
    }
    session.save().await?;
    let sso_cookie = accounts
        .issue_stateless_cookie_after(session, Some(revoked_before.saturating_add(1)))
        .await;
    let Some(refreshed) = accounts.current(session).await? else {
        return Ok(None);
    };
    Ok(Some((refreshed, sso_cookie)))
}

async fn resolve_fresh_principal(
    accounts: &FlyAccounts,
    viewer: &Viewer,
    subject: &str,
) -> Option<AccountPrincipal> {
    let service = accounts.service().ok()?;
    if let Ok(Some(principal)) = service.current_principal(viewer).await {
        return Some(principal);
    }
    let admin = service.admin_ref()?;
    let user_id = account_id(subject)?;
    let security_stamp = admin.find_security_stamp(user_id).await.ok()??;
    Some(AccountPrincipal {
        subject: subject.to_owned(),
        security_stamp,
    })
}
