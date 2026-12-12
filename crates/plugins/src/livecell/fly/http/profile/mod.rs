//! 账户页：资料、改密（仅密码账户）、两步验证、可切换的租户与退出。租户组至多列出 `ACCOUNT_TENANT_LIMIT` 个，更多时给出按名称或 id 的搜索框。

pub(in crate::livecell::fly::http) mod recovery;
mod tenants;

use super::forms::FieldIssue;
use super::pages::{render_workspace_with_csrf, sign_in_again};
use super::words::Words;
use super::{forms, Failure};
use crate::livecell::fly::FlyAccounts;
use crate::session::Session;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use kxed_livecell::elements::{HtmlDd, HtmlDl, HtmlDt, HtmlH2, HtmlSection, ToHtml};
use kxed_livecell::fly::account::{AccountError, AccountForm, AccountIdentifier, AccountInput};
use kxed_livecell::Html as Content;
use serde::Deserialize;
use std::sync::Arc;

/// `return_to` 是顶栏菜单带来的原页地址，「返回后台」与会话失效后的登录都回到那里；`search` 筛选租户组。
#[derive(Default, Deserialize)]
pub(super) struct ProfileQuery {
    pub(super) return_to: Option<String>,
    pub(super) search: Option<String>,
}

pub(super) async fn profile(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    headers: HeaderMap,
    Query(query): Query<ProfileQuery>,
) -> Result<Response, Failure> {
    profile_page(&accounts, &words, &session, &headers, None, None, &query).await
}

/// 账户页的失败反馈：服务端结论显示在页首，输入问题显示在对应字段旁。
pub(super) enum Feedback {
    Account(AccountError),
    Field(FieldIssue),
}

impl From<AccountError> for Feedback {
    fn from(error: AccountError) -> Self {
        Self::Account(error)
    }
}

/// 表单提交后重新渲染账户页，不带原页地址与搜索词。
pub(super) async fn profile_response(
    accounts: &FlyAccounts,
    words: &Words,
    session: &Session,
    feedback: Option<Feedback>,
    display_name: Option<&str>,
) -> Result<Response, Failure> {
    let query = ProfileQuery::default();
    let headers = HeaderMap::new();
    profile_page(
        accounts,
        words,
        session,
        &headers,
        feedback,
        display_name,
        &query,
    )
    .await
}

async fn profile_page(
    accounts: &FlyAccounts,
    words: &Words,
    session: &Session,
    headers: &HeaderMap,
    feedback: Option<Feedback>,
    display_name: Option<&str>,
    query: &ProfileQuery,
) -> Result<Response, Failure> {
    let (error, issue) = match feedback {
        Some(Feedback::Account(error)) => (Some(error), None),
        Some(Feedback::Field(issue)) => (None, Some(issue)),
        None => (None, None),
    };
    let t = |key: &str| words.t(key);
    let mark = |input: AccountInput, form: &str, name: &str| match issue {
        Some(issue) if issue.form == form && issue.field == name => input.error(t(issue.message)),
        _ => input,
    };
    let password = |name: &'static str, key: &str, form: &str, new: bool| {
        let input = if new {
            AccountInput::new_password(name, t(key))
        } else {
            AccountInput::current_password(name, t(key))
        };
        let input = input
            .reveal_labels(
                t("fly-account-password-show"),
                t("fly-account-password-hide"),
            )
            .required();
        mark(input, form, name)
    };
    if let Some(target) =
        accounts.hub_account_redirect(headers, "profile", query.return_to.as_deref())
    {
        return Ok(Redirect::to(&target).into_response());
    }
    let Some(viewer) = accounts.current_with_headers(session, headers).await? else {
        return Ok(sign_in_again(accounts, query.return_to.as_deref(), headers));
    };
    let service = accounts.service()?;
    let supports_password = service.supports_password();
    let profile = match accounts.resolve_account_profile(&viewer).await {
        Ok(profile) => profile,
        Err(AccountError::SignedOut | AccountError::NotFound) => {
            if accounts.stateless_claims(&viewer).is_some() {
                let page = super::status::blank(words, "fly-account-profile");
                let csrf = forms::csrf(session).await?;
                return Ok(render_workspace_with_csrf(
                    accounts,
                    words,
                    &viewer,
                    query.return_to.as_deref(),
                    &t("fly-account-profile"),
                    super::status::AccountSection::Profile,
                    page,
                    &csrf,
                    &[],
                    None,
                )
                .await);
            }
            if accounts
                .installed()
                .ok()
                .is_some_and(|installed| installed.spoke_shared_store)
            {
                let page = super::status::blank(words, "fly-account-profile");
                let csrf = forms::csrf(session).await?;
                return Ok(render_workspace_with_csrf(
                    accounts,
                    words,
                    &viewer,
                    query.return_to.as_deref(),
                    &t("fly-account-profile"),
                    super::status::AccountSection::Profile,
                    page,
                    &csrf,
                    &[],
                    None,
                )
                .await);
            }
            return Err(Failure(AccountError::SignedOut));
        }
        Err(error) => return Err(Failure(error)),
    };
    let notice = session.remove::<String>(super::session::NOTICE_KEY).await?;
    let recovery_codes = recovery::take_recovery_codes_flash(session, &viewer).await?;
    let page = super::status::blank(words, "fly-account-profile");
    let impersonated_user = viewer
        .impersonator()
        .map(|_| match profile.display_name.trim() {
            "" => profile.identifier(),
            name => name,
        });
    let page = match (error, notice) {
        (None, Some(notice)) => super::status::with_notice(page, words, &notice),
        _ => super::status::with_error(page, words, error),
    };
    let display_name = display_name.unwrap_or(&profile.display_name);
    let mut page = page;
    if let Some(codes) = recovery_codes.as_deref() {
        let heading = t("fly-account-recovery-codes-once-title");
        page = page.card(
            heading.clone(),
            recovery::render_recovery_codes_card(words, &heading, codes),
        );
    }
    page = page.form(
        AccountForm::new(accounts.path("profile"), t("fly-account-save-profile"))
            .heading(t("fly-account-basic-info"))
            .primary()
            .input(mark(
                AccountInput::text("display_name", t("fly-account-display-name"), display_name)
                    .required(),
                "profile",
                "display_name",
            )),
    );
    if !profile.identifiers.is_empty() {
        let heading = t("fly-account-identifiers");
        page = page.card(
            heading.clone(),
            render_identifiers(words, &heading, &profile.identifiers),
        );
    }
    if supports_password && !accounts.uses_external_login() {
        page = page.form(
            AccountForm::new(accounts.path("password"), t("fly-account-change-password"))
                .heading(t("fly-account-password"))
                .input(password(
                    "current_password",
                    "fly-account-current-password",
                    "password",
                    false,
                ))
                .input(
                    password("password", "fly-account-new-password", "password", true).helper(
                        words.t_or(
                            "fly-account-password-hint",
                            "至少 12 个字符",
                            "At least 12 characters",
                        ),
                    ),
                )
                .input(password(
                    "password_confirmation",
                    "fly-account-confirm-password",
                    "password",
                    true,
                )),
        );
    }
    if supports_password {
        let current = "fly-account-current-password";
        page = page.form(if profile.totp_enabled {
            AccountForm::new(accounts.path("totp-disable"), t("fly-account-totp-disable"))
                .heading(t("fly-account-two-factor"))
                .input(password("current_password", current, "totp-disable", false))
                .input(mark(
                    AccountInput::text("code", t("fly-account-code"), "")
                        .autocomplete("one-time-code")
                        .inputmode("numeric")
                        .required(),
                    "totp-disable",
                    "code",
                ))
        } else {
            AccountForm::new(accounts.path("totp-start"), t("fly-account-totp-start"))
                .heading(t("fly-account-two-factor"))
                .input(password("current_password", current, "totp-start", false))
        });
    }
    if profile.totp_enabled {
        page = page.form(recovery::regenerate_form(accounts, words, issue));
    }
    page = tenants::tenant_group(accounts, words, &viewer, query, page).await?;
    let csrf = forms::csrf(session).await?;
    let mut reply = render_workspace_with_csrf(
        accounts,
        words,
        &viewer,
        query.return_to.as_deref(),
        &t("fly-account-profile"),
        super::status::AccountSection::Profile,
        page,
        &csrf,
        &[],
        impersonated_user,
    )
    .await;
    if let Some(error) = error {
        Failure(error).apply(&mut reply);
    }
    if issue.is_some() {
        *reply.status_mut() = axum::http::StatusCode::UNPROCESSABLE_ENTITY;
    }
    Ok(reply)
}

fn render_identifiers(words: &Words, heading: &str, identifiers: &[AccountIdentifier]) -> Content {
    let mut list = HtmlDl::new().class("kxed-infolist kxed-account-identifiers");
    for item in identifiers {
        let label = identifier_label(words, &item.kind);
        list = list
            .child(
                HtmlDt::new()
                    .class("kxed-infolist-label")
                    .child(Content::text(&label)),
            )
            .child(
                HtmlDd::new()
                    .class("kxed-infolist-value")
                    .child(Content::text(&item.value)),
            );
    }
    HtmlSection::new()
        .class("kxed-account-group")
        .child(
            HtmlH2::new()
                .class("kxed-account-group-title")
                .child(Content::text(heading)),
        )
        .child(list)
        .to_html()
}

fn identifier_label(words: &Words, kind: &str) -> String {
    match kind.trim().to_ascii_lowercase().as_str() {
        "username" => words.t("fly-account-username"),
        "employee_no" | "employee-no" | "employee_id" | "employee-id" => {
            words.t_or("fly-account-identifier-employee-id", "工号", "Employee ID")
        }
        "email" => words.t_or("fly-account-identifier-email", "邮箱", "Email"),
        "phone" | "mobile" | "phone_number" | "phone-number" => {
            words.t_or("fly-account-identifier-phone", "手机号", "Phone")
        }
        _ => kind.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::render_identifiers;
    use crate::livecell::fly::http::words::Words;
    use kxed_livecell::fly::account::AccountIdentifier;

    #[test]
    fn profile_identifiers_localize_common_internal_kinds() {
        let identifiers = vec![
            AccountIdentifier::new("username", "zhangsan"),
            AccountIdentifier::new("employee_no", "E0042"),
            AccountIdentifier::new("email", "zhangsan@corp.io"),
            AccountIdentifier::new("phone", "13800138000"),
        ];

        let en_rendered =
            render_identifiers(&Words::english(), "Sign-in identifiers", &identifiers);
        let en_html = en_rendered.__rendered();
        assert!(en_html.contains("Username"), "{en_html}");
        assert!(en_html.contains("Employee ID"), "{en_html}");
        assert!(en_html.contains("Email"), "{en_html}");
        assert!(en_html.contains("Phone"), "{en_html}");
        assert!(!en_html.contains(">employee_no<"), "{en_html}");
        assert!(!en_html.contains(">username<"), "{en_html}");

        let zh_rendered = render_identifiers(&Words::chinese(), "登录标识", &identifiers);
        let zh_html = zh_rendered.__rendered();
        assert!(zh_html.contains("用户名"), "{zh_html}");
        assert!(zh_html.contains("工号"), "{zh_html}");
        assert!(zh_html.contains("邮箱"), "{zh_html}");
        assert!(zh_html.contains("手机号"), "{zh_html}");
        assert!(!zh_html.contains(">employee_no<"), "{zh_html}");
        assert!(!zh_html.contains(">username<"), "{zh_html}");
    }
}
