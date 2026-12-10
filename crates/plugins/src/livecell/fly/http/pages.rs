pub(super) use super::profile::{profile, profile_response, Feedback};
use super::words::Words;
use super::{forms, protected, status, Failure};
use crate::livecell::fly::FlyAccounts;
use crate::session::Session;
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
};
use kxed_livecell::fly::account::{AccountError, AccountForm, AccountInput, AccountPage};
use kxed_livecell::sdui::SchemaRender;
use kxed_livecell::{
    elements::{HtmlA, HtmlDiv, ToHtml},
    Html as Content,
};
use serde::Deserialize;
use std::sync::Arc;

/// `?return_to=` 是被拒页面带来的原地址：未登录时认证层已把它存成账户所属 guard 的原地址，登录完成时回到那里；已登录时直接去。
/// 凭据变更后的提示经 session 带到这里显示一次。
pub(super) async fn login(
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
            None => {
                return Ok(protected(
                    (StatusCode::BAD_REQUEST, "invalid redirect target").into_response(),
                ))
            }
        },
        _ => None,
    };
    let return_to = back.return_to.as_deref();
    if let Some(viewer) = accounts.current_with_headers(&session, &headers).await? {
        let safe_next = validated_next.and_then(|next| {
            sso.resolve_host_only_next(&next, &headers, &accounts.account_routes())
        });
        let explicit_target =
            safe_next.or_else(|| return_to.and_then(|path| accounts.return_path(path)));
        let mut target = explicit_target
            .clone()
            .unwrap_or_else(|| accounts.home(viewer.tenant()));
        if accounts.current(&session).await?.is_some() {
            if viewer.tenant().is_none() {
                let entered = super::actions::ensure_session_tenant(
                    &accounts,
                    &session,
                    super::actions::url_path(&target),
                )
                .await?;
                if explicit_target.is_none() {
                    if let Some(tenant) = entered.as_deref() {
                        target = accounts.home(Some(tenant));
                    }
                }
            }
            let sso_cookie = accounts.issue_stateless_cookie(&session).await;
            return Ok(super::actions::attach_cookie(
                protected(Redirect::to(&target).into_response()),
                sso_cookie,
            ));
        }
        return Ok(protected(Redirect::to(&target).into_response()));
    }
    if sso.enabled && sso.login_url.is_some() {
        let scheme = request_scheme.map(|ext| ext.0);
        let next_target = match validated_next.as_deref() {
            Some(valid) => Some(valid.to_owned()),
            None => match return_to {
                Some(raw) => match sso.validate_next(raw, &accounts.account_routes()) {
                    Some(valid) => Some(valid),
                    None => {
                        return Ok(protected(
                            (StatusCode::BAD_REQUEST, "invalid redirect target").into_response(),
                        ))
                    }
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
                Ok(protected(
                    (StatusCode::BAD_REQUEST, "invalid redirect host").into_response(),
                ))
            }
        };
    }
    if let Some(next) = validated_next {
        session.insert(super::session::SSO_NEXT_KEY, next).await?;
    }
    let notice = session.remove::<String>(super::session::NOTICE_KEY).await?;
    let page = match &notice {
        Some(notice) => status::notice_page(&words, "fly-account-sign-in", notice),
        None => status::page(&words, "fly-account-sign-in", None),
    };
    let csrf = forms::csrf(&session).await?;
    let page = login_form(page, &accounts, &words, &csrf, "", false, true);
    Ok(protected(
        Html(words.render_account_page(page, &csrf)).into_response(),
    ))
}

pub(super) async fn login_response(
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
    let mut reply = protected(Html(words.render_account_page(page, &csrf)).into_response());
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
        let banner = kxed_livecell::sdui::Alert::warning(t("fly-account-dev-login-banner"))
            .banner()
            .render();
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
            .input(identifier_input)
            .input(password_input)
            .input(AccountInput::checkbox(
                "remember",
                t("fly-account-remember"),
                remember,
            )),
    );
    let page = if accounts.passkeys_enabled() {
        page.child(super::passkeys::render::login_passkey_block(
            accounts, words, csrf,
        ))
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

pub(super) fn link(href: String, label: &str) -> Content {
    HtmlDiv::new()
        .class("kxed-simple-page-footer")
        .child(
            HtmlA::new()
                .class("kxed-link")
                .href(href)
                .child(Content::text(label)),
        )
        .to_html()
}

pub(super) async fn challenge(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
) -> Result<Response, Failure> {
    let verified = super::actions::pending_verified(&accounts, &session).await?;
    challenge_response(&accounts, &words, &session, verified, None).await
}

/// 代码已通过的挑战只差写入登录记录：不再要求输入代码，提交即重试。
pub(super) async fn challenge_response(
    accounts: &FlyAccounts,
    words: &Words,
    session: &Session,
    verified: bool,
    feedback: Option<Feedback>,
) -> Result<Response, Failure> {
    let (error, issue) = match feedback {
        Some(Feedback::Account(error)) => (Some(error), None),
        Some(Feedback::Field(issue)) => (None, Some(issue)),
        None => (None, None),
    };
    let t = |key: &str| words.t(key);
    let form = if verified {
        AccountForm::new(
            accounts.path("challenge"),
            t("fly-account-continue-signing-in"),
        )
        .primary()
    } else {
        let input = AccountInput::text("code", t("fly-account-code-or-recovery"), "")
            .autocomplete("one-time-code")
            .inputmode("numeric")
            .required();
        let input = match issue {
            Some(issue) => input.error(t(issue.message)),
            None => input,
        };
        AccountForm::new(accounts.path("challenge"), t("fly-account-verify"))
            .primary()
            .input(input)
    };
    let page = status::page(words, "fly-account-verify-title", error).form(form);
    let mut reply = response(page, words, session, error).await?;
    if issue.is_some() {
        *reply.status_mut() = axum::http::StatusCode::UNPROCESSABLE_ENTITY;
    }
    Ok(reply)
}

#[derive(Deserialize)]
pub(super) struct Back {
    pub(super) return_to: Option<String>,
    pub(super) next: Option<String>,
}

/// 后台顶栏菜单的退出入口：Livecell 页面拿不到账户表单的 CSRF token，GET 只给确认表单，退出仍由 POST 完成。
pub(super) async fn logout(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    headers: HeaderMap,
    Query(back): Query<Back>,
) -> Result<Response, Failure> {
    let Some(viewer) = accounts.current_with_headers(&session, &headers).await? else {
        return Ok(sign_in_again(
            &accounts,
            back.return_to.as_deref(),
            &headers,
        ));
    };
    let back = back_link(&accounts, &words, &viewer, back.return_to.as_deref());
    let page = status::page(&words, "fly-account-sign-out", None)
        .form(AccountForm::new(accounts.path("logout"), words.t("fly-account-sign-out")).primary())
        .child(back);
    render(page, &words, &session).await
}

/// 会话已不成立时转到登录页；确认页与账户页带来的原页地址通过校验时一并带上，登录后回到那一页。
pub(super) fn sign_in_again(
    accounts: &FlyAccounts,
    return_to: Option<&str>,
    headers: &HeaderMap,
) -> Response {
    let sso = accounts.effective_sso();
    if sso.enabled && sso.login_url.is_some() {
        let next = return_to.and_then(|path| sso.validate_next(path, &accounts.account_routes()));
        return match sso.login_redirect_url(next.as_deref(), headers, None) {
            Some(target) => protected(Redirect::to(&target).into_response()),
            None => protected((StatusCode::BAD_REQUEST, "invalid redirect host").into_response()),
        };
    }
    let target = match return_to.and_then(|path| accounts.return_path(path)) {
        Some(path) => accounts.sign_in_url(&path),
        None => accounts.login_path(),
    };
    protected(Redirect::to(&target).into_response())
}

/// 确认页的「返回」：顶栏菜单带来的站内地址通过校验时回到那一页，否则回到当前租户的后台首页。
pub(super) fn back_link(
    accounts: &FlyAccounts,
    words: &Words,
    viewer: &kxed_livecell::Viewer,
    return_to: Option<&str>,
) -> Content {
    let href = return_to
        .and_then(|path| accounts.return_path(path))
        .unwrap_or_else(|| accounts.home(viewer.tenant()));
    link(href, &words.t("fly-account-back-to-panel"))
}

pub(super) async fn render(
    page: AccountPage,
    words: &Words,
    session: &Session,
) -> Result<Response, Failure> {
    let csrf = forms::csrf(session).await?;
    Ok(protected(
        Html(words.render_account_page(page, &csrf)).into_response(),
    ))
}

/// 服务端结论已由 `status::page` 呈现在页首，这里只按错误种类补 HTTP 状态码。
async fn response(
    page: AccountPage,
    words: &Words,
    session: &Session,
    error: Option<AccountError>,
) -> Result<Response, Failure> {
    match error {
        Some(error) => render_error(page, words, session, error).await,
        None => render(page, words, session).await,
    }
}

pub(super) async fn render_error(
    page: AccountPage,
    words: &Words,
    session: &Session,
    error: AccountError,
) -> Result<Response, Failure> {
    let mut response = render(page, words, session).await?;
    Failure(error).apply(&mut response);
    Ok(response)
}

/// 登录后账户工作区统一外壳渲染（`/account/profile`、`/account/sessions`、`/account/tokens`、`/account/totp-*`）：
/// 1. 命中宿主 `PanelShellHandle` 且通过 Panel 准入时，经 `PanelFrame::render_app_page`（`AppLayout`）+ `Layout::static_document` 输出，自动继承宿主 Brand / Favicon / 时区切换 / 用户菜单 / 暗色切换 / 模拟横幅，但不显示左侧业务侧栏与汉堡折叠按钮；
/// 2. 无 Panel 纯账户场景或无权进 Panel 时，平滑降级使用同一个 `AppLayout` + `SubNavigation` + `Layout::static_document`。
#[allow(clippy::too_many_arguments)]
pub(super) async fn render_workspace_with_csrf(
    accounts: &FlyAccounts,
    words: &Words,
    viewer: &kxed_livecell::Viewer,
    return_to: Option<&str>,
    title: &str,
    section: status::AccountSection,
    page: AccountPage,
    csrf: &str,
    extra_styles: &[kxed_livecell::Style],
    impersonated_user: Option<&str>,
) -> Response {
    let sub_nav = status::account_sub_navigation(accounts, words, section, return_to);
    let body = page.render_panel_body(csrf);
    let mut styles = Vec::with_capacity(extra_styles.len() + 1);
    styles.push(kxed_livecell::fly::ADMIN_STYLE);
    styles.extend_from_slice(extra_styles);

    let fallback_href = return_to
        .and_then(|path| accounts.return_path(path))
        .unwrap_or_else(|| accounts.home(viewer.tenant()));
    let back_label = words.t("fly-account-back-to-panel");

    if let Some(shell) = accounts.resolve_panel_shell(return_to) {
        if let Some(params) = shell.bound_params(viewer) {
            let visit = kxed_livecell::fly::FrameVisit {
                viewer: viewer.clone(),
                active_path: None,
                params,
                language: words.language().clone(),
                return_to: fallback_href.clone(),
            };
            match (shell.framer)(visit).await {
                Ok(Some(frame)) => {
                    let rendered = frame.render_app_page(
                        words.language(),
                        Some(title),
                        Some(&sub_nav),
                        Some((&back_label, &fallback_href)),
                        words.timezone(),
                        body,
                    );
                    let html = words.render_panel_document(title, rendered, true, &styles);
                    return protected(Html(html).into_response());
                }
                Ok(None) => {
                    tracing::debug!(
                        target: "kxed::livecell",
                        panel = %shell.id,
                        "account workspace fell back to standalone layout: host panel denied access"
                    );
                }
                Err(error) => {
                    tracing::warn!(
                        target: "kxed::livecell",
                        panel = %shell.id,
                        %error,
                        "account workspace fell back to standalone layout: host panel framer failed"
                    );
                }
            }
        }
    }

    // 无 Panel 纯账户场景或尚未进入任何 Panel 时的平滑降级：仍使用同一个 `AppLayout` + `SubNavigation`。
    let body = match impersonated_user {
        Some(user) => {
            let banner = kxed_livecell::sdui::Alert::warning(words.t_with(
                "fly-panel-impersonating",
                &[("user", kxed_livecell::MessageArg::from(user.to_owned()))],
            ))
            .banner()
            .actions([kxed_livecell::sdui::Link::make(
                words.t("fly-account-stop-impersonating-title"),
                accounts.path("stop-impersonating"),
            )
            .external()
            .button()])
            .render();
            HtmlDiv::new()
                .class("kxed-fly-impersonating")
                .child(banner)
                .child(body)
                .to_html()
        }
        None => body,
    };

    let brand = if let Some(explicit) = accounts.account_brand() {
        kxed_livecell::sdui::Brand::make(words.t("fly-account-center-title"))
            .logo(explicit.clone())
            .hidden_name()
            .url(fallback_href.clone())
    } else if let Some(panel_brand) = accounts.effective_panel_brand(return_to) {
        panel_brand
    } else {
        kxed_livecell::sdui::Brand::make(words.t("fly-account-center-title"))
            .url(fallback_href.clone())
    };

    let state = serde_json::Value::Null;
    let base = kxed_livecell::RenderCtx::new("kxed-account-panel", 0)
        .with_locale(words.language().locale(), words.language().catalog());
    let ctx = base.with_schema(&state, viewer, kxed_livecell::RenderOperation::Direct);
    let mut layout = kxed_livecell::sdui::AppLayout::make()
        .brand(brand)
        .sub_navigation(sub_nav)
        .heading(title.to_owned())
        .child(body);
    if let Some(back_href) = return_to.and_then(|path| accounts.return_path(path)) {
        layout = layout.back_link(back_label, back_href);
    }
    let rendered = HtmlDiv::new()
        .class("kxed-fly")
        .child(ctx.render(layout))
        .to_html();
    let html = words.render_panel_document(title, rendered, true, &styles);
    protected(Html(html).into_response())
}
