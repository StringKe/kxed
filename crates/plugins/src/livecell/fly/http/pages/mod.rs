mod challenge;
mod login;
mod workspace;

pub(super) use super::profile::{Feedback, profile, profile_response};
use super::words::Words;
use super::{Failure, forms, protected, status};
use crate::livecell::fly::FlyAccounts;
use crate::session::Session;
pub(super) use challenge::{challenge, challenge_response};
use kxed_core::http::extract::{Query, State};
use kxed_core::http::response::{Html, IntoResponse, Redirect, Response};
use kxed_core::http::{HeaderMap, StatusCode};
use kxed_livecell::fly::account::{AccountForm, AccountPage};
pub(super) use login::{login, login_response};
use serde::Deserialize;
use std::sync::Arc;
pub(super) use workspace::{render_workspace_page_with_csrf, render_workspace_with_csrf};

pub(super) fn link(href: String, label: &str) -> status::RenderedFragment {
    status::RenderedFragment::render(kxed_view::view! {
        <div class="kxed-simple-page-footer">
            <a class="kxed-link" href={href.as_str()}>{label}</a>
        </div>
    })
}

#[derive(Deserialize)]
pub(super) struct Back {
    pub(super) return_to: Option<String>,
    pub(super) next: Option<String>,
    pub(super) prompt: Option<String>,
}

/// 退出确认页与无 CSRF 令牌时的回退入口：GET 只返回带当前会话 CSRF 的确认表单，绝不直接登出，退出仍由 POST 完成。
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
    let back_html = back_link(&accounts, &words, &viewer, back.return_to.as_deref());
    let page = status::page(&words, "fly-account-sign-out", None)
        .form(
            AccountForm::new(accounts.path("logout"), words.t("fly-account-sign-out"))
                .primary()
                .main_form(),
        )
        .child(back_html);
    let csrf = forms::csrf(&session).await?;
    Ok(render_customized(
        &accounts,
        &words,
        crate::livecell::fly::AccountPageKind::Logout,
        Some(viewer),
        &csrf,
        back.return_to.as_deref(),
        page,
    )
    .await)
}

/// 会话已不成立时转到登录页；`return_to` 仅接受当前站点的合法相对路径，跨站绝对 URL 或不可信 Host 一律回落到 `/`。
pub(super) fn sign_in_again(
    accounts: &FlyAccounts,
    return_to: Option<&str>,
    headers: &HeaderMap,
) -> Response {
    sign_in_again_with_scheme(accounts, return_to, headers, None)
}

pub(in crate::livecell::fly::http) fn sign_in_again_with_scheme(
    accounts: &FlyAccounts,
    return_to: Option<&str>,
    headers: &HeaderMap,
    scheme: Option<kxed_core::RequestScheme>,
) -> Response {
    let excluded = accounts.account_routes();
    let valid_local = return_to.and_then(|raw| crate::auth::return_path(raw, &excluded));
    let sso = accounts.effective_sso();
    if sso.enabled && sso.login_url.is_some() {
        let Some(resolved_login_url) = sso.resolve_login_url(headers, scheme) else {
            let words = Words::negotiate(accounts, headers);
            return invalid_redirect_response(accounts, &words);
        };
        let next = return_to.map(|_| {
            let local_path = valid_local.unwrap_or("/");
            let expanded = sso.expand_next(local_path, headers, scheme);
            // 跨站 SSO 登录页下未通过当前 Host 校验而未能展开为同 Host URL 时，回落到 `/` 防止相对路径错跳到 Hub。
            if !resolved_login_url.starts_with('/') && expanded.starts_with('/') {
                "/".to_owned()
            } else {
                sso.validate_next(&expanded, &excluded)
                    .unwrap_or_else(|| "/".to_owned())
            }
        });
        return match sso.login_redirect_url(next.as_deref(), headers, scheme) {
            Some(target) => protected(Redirect::to(&target).into_response()),
            None => {
                let words = Words::negotiate(accounts, headers);
                invalid_redirect_response(accounts, &words)
            }
        };
    }
    let target = match valid_local {
        Some(path) => accounts.sign_in_url(path),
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

/// 账户页和确认页共用同一返回目标，未带有效原地址时回到当前租户的登录首页。
fn panel_return_path(
    accounts: &FlyAccounts,
    viewer: &kxed_livecell::Viewer,
    return_to: Option<&str>,
) -> String {
    return_to
        .and_then(|path| accounts.return_path(path))
        .unwrap_or_else(|| accounts.home(viewer.tenant()))
}

pub(super) fn back_link(
    accounts: &FlyAccounts,
    words: &Words,
    viewer: &kxed_livecell::Viewer,
    return_to: Option<&str>,
) -> status::RenderedFragment {
    let href = panel_return_path(accounts, viewer, return_to);
    link(href, &words.t("fly-account-back-to-panel"))
}

/// 单表单账户/认证页统一渲染入口：先执行 override（`Response`/`BypassHooks` 短路跳过异步 hooks），
/// 否则并发预渲染异步 hooks 并与同步注册表归并后透传 `RenderCtx` 渲染。
pub(in crate::livecell::fly::http) async fn render_customized(
    accounts: &FlyAccounts,
    words: &Words,
    kind: crate::livecell::fly::AccountPageKind,
    viewer: Option<kxed_livecell::Viewer>,
    csrf: &str,
    return_to: Option<&str>,
    page: AccountPage,
) -> Response {
    let prepared = accounts
        .customize_page(
            kind,
            viewer.clone(),
            words.locale().as_str(),
            csrf,
            return_to,
            page,
        )
        .await;
    let (page, pre_rendered, bypass_hooks) = match prepared {
        crate::livecell::fly::customize::PreparedAccountPage::Page {
            page,
            pre_rendered,
            bypass_hooks,
        } => (*page, pre_rendered, bypass_hooks),
        crate::livecell::fly::customize::PreparedAccountPage::Response(response) => {
            return protected(response);
        }
    };
    if bypass_hooks {
        return protected(Html(words.render_account_page(page, csrf)).into_response());
    }
    let route_path = crate::livecell::fly::customize::account_route_path(accounts.base(), kind);
    let ambient = kxed_livecell::hooks::HookAmbient::new()
        .with_layout(kxed_livecell::hooks::HookLayoutKind::Simple)
        .with_account_page(kind)
        .with_route_path(&route_path)
        .with_return_path(return_to)
        .with_timezone(words.timezone());
    let runtime =
        kxed_livecell::hooks::RenderHookRuntime::new(accounts.sync_render_hooks(), ambient)
            .with_pre_rendered(&pre_rendered);
    let state = serde_json::Value::Null;
    let base_ctx = kxed_livecell::RenderCtx::new("kxed-account-simple", 0)
        .with_locale(words.language().locale(), words.language().catalog())
        .with_hook_runtime(runtime);
    let html = match viewer.as_ref() {
        Some(v) => {
            let ctx = base_ctx.with_schema(&state, v, kxed_livecell::RenderOperation::Direct);
            words.render_account_page_with_ctx(page, csrf, &ctx, accounts.base())
        }
        None => words.render_account_page_with_ctx(page, csrf, &base_ctx, accounts.base()),
    };
    protected(Html(html).into_response())
}

#[cfg(test)]
mod tests {
    use crate::livecell::fly::FlyAccounts;
    use crate::livecell::fly::http::words::Words;
    use kxed_livecell::Viewer;
    use kxed_livecell::fly::account::{
        AccountError, AccountProfile, AccountService, AccountTenant,
    };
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
    fn invalid_redirect_renders_localized_account_error_page_with_400() {
        let accounts =
            FlyAccounts::new("/account", "/admin", Arc::new(DummyService)).expect("valid accounts");

        let zh = Words::chinese();
        let zh_resp = super::invalid_redirect_response(&accounts, &zh);
        assert_eq!(zh_resp.status(), kxed_core::http::StatusCode::BAD_REQUEST);
        let zh_html =
            zh.render_account_page(super::build_invalid_redirect_page(&accounts, &zh), "");
        assert!(zh_html.contains("请求无效"), "{zh_html}");
        assert!(zh_html.contains(r#"href="/account/login""#), "{zh_html}");

        let en = Words::english();
        let en_resp = super::invalid_redirect_response(&accounts, &en);
        assert_eq!(en_resp.status(), kxed_core::http::StatusCode::BAD_REQUEST);
        let en_html =
            en.render_account_page(super::build_invalid_redirect_page(&accounts, &en), "");
        assert!(en_html.contains("Invalid request"), "{en_html}");
        assert!(en_html.contains(r#"href="/account/login""#), "{en_html}");
    }
}
