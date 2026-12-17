use super::{invalid_redirect_response, link, render_customized, Back};
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::http::{actions, forms, passkeys, protected, session, status, Failure};
use crate::livecell::fly::FlyAccounts;
use crate::session::Session;
use axum::{
    extract::{Query, State},
    http::HeaderMap,
    response::{IntoResponse, Redirect, Response},
};
use kxed_livecell::fly::account::{AccountError, AccountForm, AccountInput, AccountPage};
use std::sync::Arc;

/// `?return_to=` 是被拒页面带来的原地址：未登录时认证层已把它存成账户所属 guard 的原地址，登录完成时回到那里；已登录时直接去。
/// 凭据变更后的提示经 session 带到这里显示一次。
pub(in crate::livecell::fly::http) async fn login(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    headers: HeaderMap,
    request_scheme: Option<axum::extract::Extension<kxed_core::RequestScheme>>,
    Query(back): Query<Back>,
) -> Result<Response, Failure> {
    let sso = accounts.effective_sso();
    let validated_next = match back.next.as_deref() {
        Some(raw) if sso.enabled => match sso.validate_next(raw, &accounts.account_routes()) {
            Some(valid) => Some(valid),
            None => return Ok(invalid_redirect_response(&accounts, &words)),
        },
        _ => None,
    };
    let return_to = back.return_to.as_deref();
    let force_login = back
        .prompt
        .as_deref()
        .is_some_and(|raw| raw.split_whitespace().any(|token| token == "login"));
    if force_login {
        accounts.mark_reauth_pending(&session).await?;
    }
    let is_spoke = sso.login_url.is_some() || accounts.is_stateless_spoke();
    let mut cleared_sso: Option<axum::http::HeaderValue> = None;
    if !force_login {
        let current_viewer = if is_spoke {
            accounts.current_with_headers(&session, &headers).await?
        } else {
            accounts.current(&session).await?
        };
        if let Some(mut viewer) = current_viewer {
            let safe_next = validated_next.as_deref().and_then(|next| {
                sso.resolve_host_only_next(next, &headers, &accounts.account_routes())
            });
            let explicit_target =
                safe_next.or_else(|| return_to.and_then(|path| accounts.return_path(path)));
            let mut target = explicit_target
                .clone()
                .unwrap_or_else(|| accounts.home(viewer.tenant()));
            if !is_spoke {
                if viewer.tenant().is_none() {
                    let entered = actions::ensure_session_tenant(
                        &accounts,
                        &session,
                        actions::url_path(&target),
                    )
                    .await?;
                    if explicit_target.is_none() {
                        if let Some(tenant) = entered.as_deref() {
                            target = accounts.home(Some(tenant));
                        }
                    }
                    if let Some(refreshed) = accounts.current(&session).await? {
                        viewer = refreshed;
                    }
                }
                if let Some(required) = accounts.pending_compliance_redirect(&viewer).await? {
                    let _ = crate::livecell::fly::http::setup::store_compliance_next(
                        &accounts,
                        &session,
                        &headers,
                        explicit_target.as_deref(),
                    )
                    .await?;
                    let sso_cookie = accounts.issue_stateless_cookie(&session).await;
                    return Ok(actions::attach_cookie(
                        protected(Redirect::to(&required).into_response()),
                        sso_cookie,
                    ));
                }
                let is_cross_origin_next =
                    target.starts_with("http://") || target.starts_with("https://");
                let sso_cookie = if is_cross_origin_next && sso.enabled && sso.stateless {
                    accounts.issue_verified_stateless_cookie(&session).await
                } else {
                    accounts.issue_stateless_cookie(&session).await
                };
                if is_cross_origin_next && sso.enabled && sso.stateless && sso_cookie.is_none() {
                    if let Ok(installed) = accounts.installed() {
                        let _ = installed.auth.logout(&session).await;
                    }
                    cleared_sso = accounts.clear_stateless_cookie(Some(&viewer));
                } else {
                    return Ok(actions::attach_cookie(
                        protected(Redirect::to(&target).into_response()),
                        sso_cookie,
                    ));
                }
            } else {
                if let Some(required) = accounts.pending_compliance_redirect(&viewer).await? {
                    return Ok(protected(Redirect::to(&required).into_response()));
                }
                return Ok(protected(Redirect::to(&target).into_response()));
            }
        }
    }
    if sso.enabled && sso.login_url.is_some() {
        let scheme = request_scheme.map(|ext| ext.0);
        let next_target = match validated_next.as_deref() {
            Some(valid) => Some(valid.to_owned()),
            None => match return_to {
                Some(raw) => match sso.validate_next(raw, &accounts.account_routes()) {
                    Some(valid) => Some(valid),
                    None => return Ok(invalid_redirect_response(&accounts, &words)),
                },
                None => Some(accounts.home(None)),
            },
        }
        .map(|next| sso.expand_next(&next, &headers, scheme));
        return match sso.login_redirect_url(next_target.as_deref(), &headers, scheme) {
            Some(target) => Ok(protected(Redirect::to(&target).into_response())),
            None => {
                tracing::warn!(
                    target: "kxed::livecell",
                    "rejecting SSO login redirect: request Host is missing, invalid, or unauthorized"
                );
                Ok(invalid_redirect_response(&accounts, &words))
            }
        };
    }
    if let Some(next) = validated_next {
        session.insert(session::SSO_NEXT_KEY, next).await?;
    }
    let notice = session.remove::<String>(session::NOTICE_KEY).await?;
    let page = match &notice {
        Some(notice) => status::notice_page(&words, "fly-account-sign-in", notice),
        None => status::page(&words, "fly-account-sign-in", None),
    };
    let csrf = forms::csrf(&session).await?;
    let page = login_form(page, &accounts, &words, &csrf, "", false, true);
    let reply = render_customized(
        &accounts,
        &words,
        crate::livecell::fly::AccountPageKind::Login,
        None,
        &csrf,
        return_to,
        page,
    )
    .await;
    Ok(actions::attach_cookie(reply, cleared_sso))
}

pub(in crate::livecell::fly::http) async fn login_response(
    accounts: &FlyAccounts,
    words: &Words,
    session: &Session,
    username: &str,
    remember: bool,
    error: Option<AccountError>,
) -> Result<Response, Failure> {
    let csrf = forms::csrf(session).await?;
    let page = status::page(words, "fly-account-sign-in", error);
    let page = login_form(page, accounts, words, &csrf, username, remember, false);
    let mut reply = render_customized(
        accounts,
        words,
        crate::livecell::fly::AccountPageKind::Login,
        None,
        &csrf,
        None,
        page,
    )
    .await;
    if let Some(err) = error {
        Failure(err).apply(&mut reply);
    }
    Ok(reply)
}

fn login_form(
    page: AccountPage,
    accounts: &FlyAccounts,
    words: &Words,
    csrf: &str,
    username: &str,
    remember: bool,
    prefill: bool,
) -> AccountPage {
    let t = |key: &str| words.t(key);
    let page = match accounts.login_subheading() {
        Some(text) => page.subheading(words.resolve(text)),
        None => page,
    };
    let dev_login = accounts.dev_login();
    let page = if dev_login.is_some() {
        let banner =
            kxed_livecell::sdui::Alert::warning(t("fly-account-dev-login-banner")).banner();
        status::with(page, banner)
    } else {
        page
    };
    let prefill_username = if prefill && username.is_empty() {
        dev_login
            .as_ref()
            .map(|dev| dev.username.as_str())
            .unwrap_or(username)
    } else {
        username
    };
    let mut password_input = AccountInput::current_password("password", t("fly-account-password"))
        .reveal_labels(
            t("fly-account-password-show"),
            t("fly-account-password-hide"),
        )
        .required();
    if prefill {
        if let Some(dev) = &dev_login {
            password_input = password_input.prefilled_value(dev.password.as_str());
        }
    }
    let login_field = accounts.login_field();
    let mut identifier_input = AccountInput::text(
        "username",
        words.resolve_label(&login_field.label),
        prefill_username,
    )
    .input_type(&login_field.input_type)
    .autocomplete(&login_field.autocomplete)
    .required();
    if let Some(placeholder) = &login_field.placeholder {
        identifier_input = identifier_input.placeholder(words.resolve_label(placeholder));
    }
    let page = page.form(
        AccountForm::new(accounts.path("login"), t("fly-account-sign-in"))
            .primary()
            .main_form()
            .input(identifier_input)
            .input(password_input)
            .input(AccountInput::checkbox(
                "remember",
                t("fly-account-remember"),
                remember,
            )),
    );
    let page = if accounts.is_passkeys_enabled() {
        page.child(passkeys::render::login_passkey_block(accounts, words, csrf))
    } else {
        page
    };
    // 登录页 GET 时认证层已存下原地址，注册完成后同样取出，链接不必再带 `return_to`。
    if accounts.signup_open() {
        page.child(link(
            accounts.path("register"),
            &t("fly-account-register-link"),
        ))
    } else {
        page
    }
}
