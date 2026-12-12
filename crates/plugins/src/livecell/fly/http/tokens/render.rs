use super::abilities::render_abilities_block;
use super::list::token_list;
use super::select::render_expiry_select;
use super::PageView;
use crate::livecell::fly::http::status::{self, RenderedFragment};
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::fly::account::{
    expiry_choices, render_mcp_guide_to, AccountPage, AccountProfile, ApiTokenError,
    ApiTokenService, ApiTokenSummary, IssuedApiToken, MAX_API_TOKEN_NAME_CHARS,
};
use kxed_livecell::sdui::{Alert, Code};
use kxed_livecell::{MessageArg, RenderSsr, Viewer};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

pub(super) fn tokens_url(accounts: &FlyAccounts, return_to: Option<&str>) -> String {
    let base = accounts.path("tokens");
    match return_to.and_then(|path| accounts.return_path(path)) {
        Some(path) => format!(
            "{base}?return_to={}",
            utf8_percent_encode(&path, NON_ALPHANUMERIC)
        ),
        None => base,
    }
}

pub(super) fn build_page(
    accounts: &FlyAccounts,
    words: &Words,
    viewer: &Viewer,
    _profile: &AccountProfile,
    tokens: &[ApiTokenSummary],
    csrf: &str,
    view: &PageView<'_>,
) -> AccountPage {
    let t = |key: &str| words.t(key);
    let paused_reason = accounts.token_issuance_paused_reason();
    let subheading_key = if paused_reason.is_some() {
        "fly-api-tokens-subheading-paused"
    } else if accounts.api_tokens_catalog().unwrap_or(&[]).is_empty() {
        "fly-api-tokens-subheading-full"
    } else {
        "fly-api-tokens-subheading"
    };
    let mut page = status::blank(words, "fly-api-tokens-title").subheading(t(subheading_key));
    if let Some(raw_reason) = paused_reason {
        let description = if raw_reason.trim().is_empty() {
            t("fly-api-tokens-issuance-paused")
        } else {
            raw_reason.trim().to_owned()
        };
        page = status::with(
            page,
            Alert::warning(t("fly-api-tokens-paused-title")).description(description),
        );
    }
    let impersonating = viewer.impersonator().is_some();
    if impersonating {
        page = status::with(
            page,
            Alert::warning(t("fly-api-tokens-impersonation-forbidden")),
        );
    }
    if let Some(error) = view.error {
        let mut alert = Alert::error(t(error.message_key()));
        if error == ApiTokenError::IssuancePaused {
            if let Some(reason) = paused_reason.map(str::trim).filter(|s| !s.is_empty()) {
                alert = alert.description(reason.to_owned());
            }
        }
        page = status::with(page, alert);
    } else if let Some(notice) = view.notice {
        page = status::with_notice(page, words, notice);
    }
    if let Some(issued) = view.newly_issued {
        page = status::with(page, reveal_block(words, issued));
    }
    let list_html = token_list(accounts, words, tokens, csrf, view.return_to);
    if paused_reason.is_none() {
        page = page.card(
            t("fly-api-tokens-create-heading"),
            issue_form(accounts, words, csrf, impersonating, view),
        );
    }
    page = page.card(t("fly-api-tokens-list-heading"), list_html);
    if paused_reason.is_none() {
        if let Some(guide) = accounts.mcp_guide() {
            let lang = words.locale().to_string();
            page = page.card(
                guide.resolved_title(&lang),
                RenderedFragment::render(|sink| render_mcp_guide_to(guide, &lang, sink)),
            );
        }
    }
    page
}

fn reveal_block(words: &Words, issued: &IssuedApiToken) -> RenderedFragment {
    let t = |key: &str| words.t(key);
    let warning = Alert::warning(t("fly-api-tokens-reveal-title"))
        .description(t("fly-api-tokens-reveal-warning"));
    let code = Code::block(issued.plain_token.clone())
        .copyable()
        .copy_label(t("fly-api-tokens-copy"));
    let dismiss_label = t("fly-api-tokens-dismiss");
    RenderedFragment::render(|sink| {
        let warning_view = kxed_view::Lazy::new(|sink: &mut kxed_view::RenderSink<'_>| {
            warning.render_to(sink);
        });
        let code_view = kxed_view::Lazy::new(|sink: &mut kxed_view::RenderSink<'_>| {
            code.render_to(sink);
        });
        sink.render(kxed_view::view! {
            <section class="kxed-fly-pat-reveal" role="status">
                {warning_view}
                {code_view}
                <div class="kxed-fly-pat-reveal-actions">
                    <button
                        type="button"
                        class="kxed-button kxed-button-outlined"
                        data-kxed-size="sm"
                        data-kxed-dismiss-target=".kxed-fly-pat-reveal"
                    >
                        {dismiss_label.as_str()}
                    </button>
                </div>
            </section>
        });
    })
}

fn issue_form(
    accounts: &FlyAccounts,
    words: &Words,
    csrf: &str,
    impersonating: bool,
    view: &PageView<'_>,
) -> RenderedFragment {
    let t = |key: &str| words.t(key);
    let catalog = accounts.api_tokens_catalog().unwrap_or(&[]);
    let choices = expiry_choices(accounts.max_expiry_days());
    let action = accounts.path("tokens");
    let return_to = view.return_to.and_then(|path| accounts.return_path(path));
    let placeholder = words.t_or(
        "fly-api-tokens-name-placeholder",
        "例如：Claude MCP、CI 部署脚本",
        "e.g. Claude MCP, CI deploy script",
    );
    let expires_label = t("fly-api-tokens-expires-in");
    let expiry_options: Vec<(String, String)> = choices
        .into_iter()
        .map(|days| {
            let label = words.t_with(
                "fly-api-tokens-expiry-days",
                &[("days", MessageArg::from(i64::from(days)))],
            );
            (days.to_string(), label)
        })
        .collect();
    let selected_days = view.draft.expires_in_days.to_string();
    let max_len = MAX_API_TOKEN_NAME_CHARS.to_string();
    RenderedFragment::render(|sink| {
        let heading = t("fly-api-tokens-create-heading");
        let name_label = t("fly-api-tokens-name");
        let create_label = t("fly-api-tokens-create");
        let expires_label_str = expires_label.as_str();
        let return_to_str = return_to.as_deref();
        let expiry_select = kxed_view::Lazy::new(|sink: &mut kxed_view::RenderSink<'_>| {
            render_expiry_select(
                expires_label_str,
                &selected_days,
                &expiry_options,
                impersonating,
                sink,
            );
        });
        sink.render(kxed_view::view! {
            <form method="post" action={action.as_str()} class="kxed-fly-pat-form">
                <h2>{heading.as_str()}</h2>
                <input type="hidden" name="csrf" value={csrf}>
                @match return_to_str {
                    Some(back) => {
                        <input type="hidden" name="return_to" value={back}>
                    },
                    None => {},
                }
                <div class="kxed-fly-pat-inline-fields">
                    <div class="kxed-field">
                        <label class="kxed-label" for="kxed-fly-pat-name">
                            {name_label.as_str()}
                        </label>
                        <div class="kxed-input-wrap">
                            <input
                                class="kxed-input"
                                type="text"
                                id="kxed-fly-pat-name"
                                name="name"
                                value={view.draft.name.as_str()}
                                maxlength={max_len.as_str()}
                                placeholder={placeholder.as_str()}
                                autocomplete="off"
                                data-1p-ignore="true"
                                required
                                disabled={impersonating}
                            >
                        </div>
                    </div>
                    <div class="kxed-field">
                        <label class="kxed-label" for="kxed-fly-pat-expiry">
                            {expires_label_str}
                        </label>
                        {expiry_select}
                    </div>
                </div>
                @if !catalog.is_empty() {
                    {kxed_view::Lazy::new(|sink: &mut kxed_view::RenderSink<'_>| {
                        render_abilities_block(
                            words,
                            catalog,
                            impersonating,
                            &view.draft.abilities,
                            sink,
                        );
                    })}
                }
                <button
                    type="submit"
                    class="kxed-button kxed-color-primary"
                    disabled={impersonating}
                >
                    {create_label.as_str()}
                </button>
            </form>
        });
    })
}

#[cfg(test)]
mod tests {
    use super::{issue_form, reveal_block};
    use crate::livecell::fly::http::tokens::{FormDraft, PageView};
    use crate::livecell::fly::http::words::Words;
    use crate::livecell::fly::FlyAccounts;
    use kxed_livecell::fly::account::{
        AbilityOption, AccountError, AccountProfile, AccountService, AccountTenant,
        ApiTokenSummary, IssuedApiToken,
    };
    use kxed_livecell::Viewer;
    use std::collections::BTreeSet;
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
    fn token_issue_form_uses_inline_fields_with_abilities_and_placeholder() {
        let accounts = FlyAccounts::new("/account", "/admin", Arc::new(DummyService))
            .expect("valid accounts")
            .with_api_tokens([AbilityOption::new("mcp.read", "Read MCP", "Read access")]);
        let words = Words::chinese();
        let draft = FormDraft {
            name: String::new(),
            abilities: BTreeSet::new(),
            expires_in_days: 7,
        };
        let view = PageView {
            return_to: None,
            notice: None,
            error: None,
            newly_issued: None,
            draft: &draft,
        };
        let rendered = issue_form(&accounts, &words, "csrf-tok", false, &view);
        let html = rendered.as_str();
        assert!(html.contains("kxed-fly-pat-inline-fields"), "{html}");
        assert!(html.contains("placeholder=\""), "{html}");
        assert!(html.contains("kxed-fly-pat-abilities"), "{html}");
    }

    #[test]
    fn token_reveal_block_renders_dismiss_button() {
        let words = Words::chinese();
        let issued = IssuedApiToken {
            summary: ApiTokenSummary {
                id: "tok-1".to_owned(),
                name: "MCP".to_owned(),
                abilities: vec!["*".to_owned()],
                created_at: 1_700_000_000,
                last_used_at: None,
                expires_at: 1_702_592_000,
            },
            plain_token: "kx_tok_secret_value".to_owned(),
        };
        let rendered = reveal_block(&words, &issued);
        let html = rendered.as_str();
        assert!(
            html.contains(r#"data-kxed-dismiss-target=".kxed-fly-pat-reveal""#),
            "{html}"
        );
        assert!(html.contains("我已保存"), "{html}");
    }
}
