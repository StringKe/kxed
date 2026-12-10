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
    elements::{HtmlA, HtmlButton, HtmlDiv, HtmlForm, HtmlInput, HtmlLabel, HtmlP, HtmlSpan, ToHtml},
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
            None => return Ok(invalid_redirect_response(&accounts, &words)),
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
    let csrf = forms::csrf(session).await?;
    let page = build_challenge_page(accounts, words, &csrf, verified, error, issue);
    let mut reply = protected(Html(words.render_account_page(page, &csrf)).into_response());
    if let Some(err) = error {
        Failure(err).apply(&mut reply);
    }
    if issue.is_some() {
        *reply.status_mut() = axum::http::StatusCode::UNPROCESSABLE_ENTITY;
    }
    Ok(reply)
}

fn build_challenge_page(
    accounts: &FlyAccounts,
    words: &Words,
    csrf: &str,
    verified: bool,
    error: Option<AccountError>,
    issue: Option<forms::FieldIssue>,
) -> AccountPage {
    let page = status::page(words, "fly-account-verify-title", error);
    if verified {
        page.form(
            AccountForm::new(
                accounts.path("challenge"),
                words.t("fly-account-continue-signing-in"),
            )
            .primary(),
        )
    } else {
        page.child(challenge_code_form(accounts, words, csrf, issue))
    }
}

fn challenge_code_form(
    accounts: &FlyAccounts,
    words: &Words,
    csrf: &str,
    issue: Option<forms::FieldIssue>,
) -> Content {
    let t = |key: &str| words.t(key);
    let submit_label = t("fly-account-verify");
    let field_id = "kxed-account-0-code";
    let error_id = "kxed-account-0-code-error";
    let mut input = HtmlInput::new()
        .class("kxed-input")
        .attr("type", "text")
        .attr("name", "code")
        .attr("id", field_id)
        .attr("autocomplete", "one-time-code")
        .attr("maxlength", "4096")
        .attr("required", "")
        .attr("aria-required", "true")
        .autofocus(true)
        .attr("value", "");
    if issue.is_some() {
        input = input
            .attr("aria-invalid", "true")
            .attr("aria-describedby", error_id);
    }
    let label = HtmlLabel::new()
        .attr("for", field_id)
        .class("kxed-label")
        .child(Content::text(&t("fly-account-code-or-recovery")))
        .child(
            HtmlSpan::new()
                .class("kxed-required")
                .attr("aria-hidden", "true")
                .child(Content::text(" *")),
        );
    let mut field = HtmlDiv::new().class("kxed-field");
    if issue.is_some() {
        field = field.class("kxed-field-invalid");
    }
    field = field
        .child(label)
        .child(HtmlDiv::new().class("kxed-input-wrap").child(input));
    if let Some(issue) = issue {
        field = field.child(
            HtmlP::new()
                .attr("id", error_id)
                .class("kxed-error")
                .child(Content::text(&t(issue.message))),
        );
    }
    HtmlForm::new()
        .attr("method", "post")
        .attr("action", accounts.path("challenge"))
        .class("kxed-account-form")
        .attr("aria-label", &submit_label)
        .attr("data-kxed-submit-guard", "true")
        .child(
            HtmlInput::new()
                .attr("type", "hidden")
                .attr("name", "csrf")
                .attr("value", csrf),
        )
        .child(field)
        .child(
            HtmlButton::new()
                .attr("type", "submit")
                .class("kxed-button kxed-color-primary")
                .child(Content::text(&submit_label)),
        )
        .to_html()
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
            None => {
                let words = Words::negotiate(accounts, headers);
                invalid_redirect_response(accounts, &words)
            }
        };
    }
    let target = match return_to.and_then(|path| accounts.return_path(path)) {
        Some(path) => accounts.sign_in_url(&path),
        None => accounts.login_path(),
    };
    protected(Redirect::to(&target).into_response())
}

fn invalid_redirect_response(accounts: &FlyAccounts, words: &Words) -> Response {
    let page = build_invalid_redirect_page(accounts, words);
    let mut response = protected(Html(words.render_account_page(page, "")).into_response());
    *response.status_mut() = StatusCode::BAD_REQUEST;
    response
}

fn build_invalid_redirect_page(accounts: &FlyAccounts, words: &Words) -> AccountPage {
    let recovery = if accounts.uses_external_login() {
        (accounts.home(None), "fly-account-back-to-panel")
    } else {
        (accounts.login_path(), "fly-account-sign-in")
    };
    let block = status::failure(
        words,
        words.t("fly-invalid-request"),
        kxed_livecell::sdui::ResultStatus::Error,
        Some(recovery),
    );
    status::with(status::blank(words, "fly-invalid-request-title"), block)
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
    if let Some(launcher_url) = accounts
        .app_launcher_url()
        .and_then(|raw| crate::livecell::fly::session::expand_admin_url(&raw, viewer))
    {
        layout = layout.app_launcher(launcher_url, words.t("fly-app-launcher"));
    }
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

#[cfg(test)]
mod tests {
    use super::build_challenge_page;
    use crate::livecell::fly::http::forms::FieldIssue;
    use crate::livecell::fly::http::words::Words;
    use crate::livecell::fly::FlyAccounts;
    use kxed_livecell::fly::account::{
        AccountError, AccountProfile, AccountService, AccountTenant,
    };
    use kxed_livecell::Viewer;
    use std::sync::Arc;

    struct DummyService;

    impl AccountService for DummyService {
        async fn is_session_valid(&self, _: &Viewer, _: &str) -> Result<bool, AccountError> {
            Ok(false)
        }
        async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, AccountError> {
            Ok(false)
        }
        async fn profile(&self, _: &Viewer) -> Result<AccountProfile, AccountError> {
            Err(AccountError::SignedOut)
        }
        async fn update_profile(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
            Ok(())
        }
        async fn tenants(&self, _: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
            Ok(Vec::new())
        }
        async fn select_tenant(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
            Ok(())
        }
    }

    #[test]
    fn challenge_page_omits_numeric_inputmode_and_autofocuses_code_input() {
        let accounts =
            FlyAccounts::new("/account", "/admin", Arc::new(DummyService)).expect("valid accounts");
        let words = Words::english();
        let page = build_challenge_page(&accounts, &words, "csrf-tok", false, None, None);
        let html = words.render_account_page(page, "csrf-tok");

        let code_idx = html.find(r#"name="code""#).expect("code input");
        let tag_start = html[..code_idx].rfind('<').expect("input tag start");
        let tag_end = code_idx + html[code_idx..].find('>').expect("input tag end");
        let code_tag = &html[tag_start..=tag_end];

        assert!(
            !code_tag.contains(r#"inputmode="numeric""#),
            "2FA challenge input must not force numeric inputmode: {code_tag}"
        );
        assert!(
            code_tag.contains("autofocus"),
            "2FA challenge input must have autofocus: {code_tag}"
        );
        assert!(
            code_tag.contains(r#"autocomplete="one-time-code""#),
            "{code_tag}"
        );
        assert!(html.contains(r#"data-kxed-submit-guard="true""#), "{html}");

        let invalid_page = build_challenge_page(
            &accounts,
            &words,
            "csrf-tok",
            false,
            None,
            Some(FieldIssue::new(
                "challenge",
                "code",
                "fly-account-field-required",
            )),
        );
        let invalid_html = words.render_account_page(invalid_page, "csrf-tok");
        assert!(invalid_html.contains(r#"aria-invalid="true""#), "{invalid_html}");
        assert!(
            invalid_html.contains(r#"aria-describedby="kxed-account-0-code-error""#),
            "{invalid_html}"
        );
        assert!(
            invalid_html.contains("kxed-field-invalid"),
            "{invalid_html}"
        );
    }

    #[test]
    fn invalid_redirect_renders_localized_account_error_page_with_400() {
        let accounts =
            FlyAccounts::new("/account", "/admin", Arc::new(DummyService)).expect("valid accounts");

        let zh = Words::chinese();
        let zh_resp = super::invalid_redirect_response(&accounts, &zh);
        assert_eq!(zh_resp.status(), axum::http::StatusCode::BAD_REQUEST);
        let zh_html = zh.render_account_page(super::build_invalid_redirect_page(&accounts, &zh), "");
        assert!(zh_html.contains("请求无效"), "{zh_html}");
        assert!(zh_html.contains(r#"href="/account/login""#), "{zh_html}");

        let en = Words::english();
        let en_resp = super::invalid_redirect_response(&accounts, &en);
        assert_eq!(en_resp.status(), axum::http::StatusCode::BAD_REQUEST);
        let en_html = en.render_account_page(super::build_invalid_redirect_page(&accounts, &en), "");
        assert!(en_html.contains("Invalid request"), "{en_html}");
        assert!(en_html.contains(r#"href="/account/login""#), "{en_html}");
    }
}
