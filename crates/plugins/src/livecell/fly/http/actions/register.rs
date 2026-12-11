//! 自助注册页：用户名、密码与确认密码。提交经 `FlyAccounts` 的注册入口占登录同一份来源额度、开户并建立登录，落点与登录相同：先回到 `return_to` 或登录页存下的原地址，没有时回到 home。

use super::super::source::LoginSource;
use super::{forms, landing, pages, redirect, Failure, FlyAccounts, Words};
use crate::session::Session;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use forms::{FieldIssue, PostedForm};
use kxed_livecell::fly::account::{AccountError, AccountForm, AccountInput};
use pages::Feedback;
use std::sync::Arc;

/// `?return_to=` 校验后随表单带回；已登录时与登录页一样直接去那里。
pub(in crate::livecell::fly::http) async fn page(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    Query(back): Query<pages::Back>,
) -> Result<Response, Failure> {
    let return_to = back.return_to.and_then(|path| accounts.return_path(&path));
    if let Some(viewer) = accounts.current(&session).await? {
        let target = return_to.unwrap_or_else(|| accounts.home(viewer.tenant()));
        return Ok(redirect(&target));
    }
    form(&accounts, &words, &session, "", return_to.as_deref(), None).await
}

pub(in crate::livecell::fly::http) async fn submit(
    State(accounts): State<Arc<FlyAccounts>>,
    source: LoginSource,
    words: Words,
    session: Session,
    PostedForm(fields): PostedForm,
) -> Result<Response, Failure> {
    forms::verify(&session, &fields).await?;
    let limit = accounts.installed()?.config.max_credential_bytes;
    let return_to = fields.return_to.as_deref();
    let return_to = return_to.and_then(|path| accounts.return_path(path));
    let feedback = match credentials(&fields, limit) {
        Ok((username, password)) => {
            match accounts
                .sign_up(&session, source.ip, source.user_agent, username, password)
                .await
            {
                Ok(_) => {
                    let intended = landing::take_intended(&accounts, &session).await?;
                    let target = return_to.or(intended);
                    let target = landing::landing(&accounts, &session, target).await?;
                    let sso_cookie = accounts.issue_stateless_cookie(&session).await;
                    return Ok(super::attach_cookie(redirect(&target), sso_cookie));
                }
                // 账户页的同一结论说的是「新密码」，注册页另用自己的文案，就近报在密码字段旁。
                Err(AccountError::PasswordRejected) => Feedback::Field(FieldIssue::new(
                    "register",
                    "password",
                    "fly-account-register-password-rejected",
                )),
                Err(error) => Feedback::Account(error),
            }
        }
        Err(issue) => Feedback::Field(issue),
    };
    let username = fields.username.as_deref().unwrap_or("");
    let return_to = return_to.as_deref();
    form(
        &accounts,
        &words,
        &session,
        username,
        return_to,
        Some(feedback),
    )
    .await
}

/// 缺失、超长与两次密码不一致是输入问题，就近报在字段旁，不占来源额度。
fn credentials(fields: &forms::Fields, limit: usize) -> Result<(&str, &str), FieldIssue> {
    let username = fields.field(&fields.username, "register", "username", limit)?;
    let password = fields.field(&fields.password, "register", "password", limit)?;
    if fields.password_confirmation.as_deref() != Some(password) {
        return Err(FieldIssue::new(
            "register",
            "password_confirmation",
            "fly-account-register-password-mismatch",
        ));
    }
    Ok((username, password))
}

fn build_register_page(
    accounts: &FlyAccounts,
    words: &Words,
    username: &str,
    return_to: Option<&str>,
    error: Option<AccountError>,
    issue: Option<FieldIssue>,
) -> kxed_livecell::fly::account::AccountPage {
    let t = |key: &str| words.t(key);
    let mark = |input: AccountInput, name: &str| match issue {
        Some(issue) if issue.field == name => input.error(t(issue.message)),
        _ => input,
    };
    let username = AccountInput::text("username", t("fly-account-username"), username)
        .autocomplete("username")
        .required();
    let password = AccountInput::new_password("password", t("fly-account-password"))
        .helper(words.t_or(
            "fly-account-password-hint",
            "至少 12 个字符",
            "At least 12 characters",
        ))
        .reveal_labels(
            t("fly-account-password-show"),
            t("fly-account-password-hide"),
        )
        .required();
    let confirmation =
        AccountInput::new_password("password_confirmation", t("fly-account-repeat-password"))
            .reveal_labels(
                t("fly-account-password-show"),
                t("fly-account-password-hide"),
            )
            .required();
    let mut register = AccountForm::new(accounts.path("register"), t("fly-account-register"))
        .primary()
        .input(mark(username, "username"))
        .input(mark(password, "password"))
        .input(mark(confirmation, "password_confirmation"));
    let sign_in = match return_to {
        Some(path) => {
            register = register.hidden("return_to", path);
            accounts.sign_in_url(path)
        }
        None => accounts.login_path(),
    };
    super::super::status::page(words, "fly-account-register", error)
        .form(register)
        .child(pages::link(sign_in, &t("fly-account-sign-in-link")))
}

/// 服务端结论（用户名已被占用、密码太短、限流）贴在表单上方并带对应状态码，输入问题是 422；用户名保留，密码要求重新输入。
async fn form(
    accounts: &FlyAccounts,
    words: &Words,
    session: &Session,
    username: &str,
    return_to: Option<&str>,
    feedback: Option<Feedback>,
) -> Result<Response, Failure> {
    let (error, issue) = match feedback {
        Some(Feedback::Account(error)) => (Some(error), None),
        Some(Feedback::Field(issue)) => (None, Some(issue)),
        None => (None, None),
    };
    let page = build_register_page(accounts, words, username, return_to, error, issue);
    let csrf = forms::csrf(session).await?;
    let page = match accounts
        .customize_page(
            crate::livecell::fly::AccountPageKind::Register,
            None,
            words.locale().as_str(),
            &csrf,
            return_to,
            page,
        )
        .await
    {
        crate::livecell::fly::AccountPageOutcome::Page(page) => *page,
        crate::livecell::fly::AccountPageOutcome::Response(response) => {
            return Ok(super::super::protected(response));
        }
    };
    let mut reply = match error {
        Some(error) => pages::render_error(page, words, session, error).await?,
        None => pages::render(page, words, session).await?,
    };
    if issue.is_some() {
        *reply.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::build_register_page;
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
    fn register_password_input_renders_helper_hint_with_aria_describedby() {
        let accounts =
            FlyAccounts::new("/account", "/admin", Arc::new(DummyService)).expect("valid accounts");
        let zh = Words::chinese();
        let zh_html = zh.render_account_page(
            build_register_page(&accounts, &zh, "", None, None, None),
            "csrf-tok",
        );
        assert!(zh_html.contains("至少 12 个字符"), "{zh_html}");
        assert!(zh_html.contains("aria-describedby="), "{zh_html}");

        let en = Words::english();
        let en_html = en.render_account_page(
            build_register_page(&accounts, &en, "", None, None, None),
            "csrf-tok",
        );
        assert!(en_html.contains("At least 12 characters"), "{en_html}");
    }
}
