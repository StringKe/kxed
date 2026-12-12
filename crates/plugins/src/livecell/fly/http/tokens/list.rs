use crate::livecell::fly::http::status::RenderedFragment;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::fly::account::ApiTokenSummary;
use kxed_livecell::sdui::{render_timestamp_in_tz, Badge, Color, EmptyState, Link, Schema, Size};
use kxed_livecell::{RenderSink, RenderSsr};

pub(super) fn token_list(
    accounts: &FlyAccounts,
    words: &Words,
    tokens: &[ApiTokenSummary],
    csrf: &str,
    return_to: Option<&str>,
) -> RenderedFragment {
    let t = |key: &str| words.t(key);
    let is_paused = accounts.token_issuance_paused_reason().is_some();
    RenderedFragment::render(|sink| {
        let heading = t("fly-api-tokens-list-heading");
        let catalog = accounts.api_tokens_catalog().unwrap_or(&[]);
        let show_abilities = !catalog.is_empty()
            || (is_paused && tokens.iter().any(|tok| !tok.abilities.is_empty()));
        let tz = words.timezone();
        let mut cols = vec!["fly-api-tokens-name"];
        if show_abilities {
            cols.push("fly-api-tokens-abilities");
        }
        cols.extend([
            "fly-api-tokens-created-at",
            "fly-api-tokens-last-used-at",
            "fly-api-tokens-expires-at",
            "fly-api-tokens-actions",
        ]);
        let cols = cols.as_slice();
        let revoke_action = accounts.path("tokens/revoke");
        let revoke_action_str = revoke_action.as_str();
        let back = return_to.and_then(|path| accounts.return_path(path));
        let back_str = back.as_deref();
        let revoke_label = t("fly-api-tokens-revoke");
        let revoke_label_str = revoke_label.as_str();
        let revoke_confirm = t("fly-api-tokens-revoke-confirm");
        let revoke_confirm_str = revoke_confirm.as_str();
        let revoke_confirm_action = t("fly-api-tokens-revoke-confirm-action");
        let revoke_confirm_action_str = revoke_confirm_action.as_str();
        let never_used_label = t("fly-api-tokens-never-used");
        let never_used_label_str = never_used_label.as_str();
        let full_access_label = t("fly-api-tokens-full-access");
        let full_access_label_str = full_access_label.as_str();

        sink.render(kxed_view::view! {
            <div class="kxed-account-form">
                <h2>{heading.as_str()}</h2>
                @if tokens.is_empty() {
                    {kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
                        let mut empty = EmptyState::make()
                            .title(t("fly-api-tokens-empty"))
                            .description(t("fly-api-tokens-empty-description"));
                        if !is_paused {
                            empty = empty.actions(
                                Schema::new().component(
                                    Link::make(
                                        words.t_or(
                                            "fly-api-tokens-empty-cta",
                                            "创建第一个令牌",
                                            "Create your first token",
                                        ),
                                        "#kxed-fly-pat-name",
                                    )
                                    .external()
                                    .button()
                                    .color(Color::Primary)
                                    .size(Size::Sm),
                                ),
                            );
                        }
                        empty.render_to(sink);
                    })}
                } else {
                    <div class="kxed-fly-pat-table-wrap" tabindex="0">
                        <table class="kxed-fly-pat-table">
                            <thead>
                                <tr>
                                    @for key in cols key=*key {
                                        <th>{t(key)}</th>
                                    }
                                </tr>
                            </thead>
                            <tbody>
                                @for token in tokens key=token.id.as_str() {
                                    <tr>
                                        <td class="kxed-fly-pat-name-cell" title={token.name.as_str()}>
                                            {token.name.as_str()}
                                        </td>
                                        @if show_abilities {
                                            <td>
                                                <div class="kxed-fly-pat-badges">
                                                    {kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
                                                        for code in &token.abilities {
                                                            let (label, color) = if code == "*" {
                                                                (full_access_label_str.to_owned(), Color::Primary)
                                                            } else {
                                                                let label = catalog
                                                                    .iter()
                                                                    .find(|item| item.code == *code)
                                                                    .map_or_else(|| code.clone(), |item| item.label.clone());
                                                                (label, Color::Default)
                                                            };
                                                            Badge::make(label)
                                                                .color(color)
                                                                .size(Size::Sm)
                                                                .render_to(sink);
                                                        }
                                                    })}
                                                </div>
                                            </td>
                                        }
                                        <td class="kxed-fly-pat-meta">
                                            {kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
                                                render_timestamp_in_tz(token.created_at, tz).render_to(sink);
                                            })}
                                        </td>
                                        <td class="kxed-fly-pat-meta">
                                            @match token.last_used_at {
                                                Some(ts) => {
                                                    {kxed_view::Lazy::new(move |sink: &mut RenderSink<'_>| {
                                                        render_timestamp_in_tz(ts, tz).render_to(sink);
                                                    })}
                                                },
                                                None => {
                                                    <span class="kxed-fly-pat-meta">{never_used_label_str}</span>
                                                },
                                            }
                                        </td>
                                        <td class="kxed-fly-pat-meta">
                                            {kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
                                                render_timestamp_in_tz(token.expires_at, tz).render_to(sink);
                                            })}
                                        </td>
                                        <td class="kxed-fly-pat-actions-cell">
                                            <details class="kxed-fly-pat-details">
                                                <summary
                                                    class="kxed-button kxed-button-outlined kxed-color-danger"
                                                    data-kxed-size="sm"
                                                >
                                                    {revoke_label_str}
                                                </summary>
                                                <p>{revoke_confirm_str}</p>
                                                <form
                                                    method="post"
                                                    action={revoke_action_str}
                                                    data-kxed-submit-guard="true"
                                                >
                                                    <input type="hidden" name="csrf" value={csrf}>
                                                    <input type="hidden" name="token_id" value={token.id.as_str()}>
                                                    @match back_str {
                                                        Some(back_val) => {
                                                            <input type="hidden" name="return_to" value={back_val}>
                                                        },
                                                        None => {},
                                                    }
                                                    <button
                                                        type="submit"
                                                        class="kxed-button kxed-color-danger"
                                                        data-kxed-size="sm"
                                                    >
                                                        {revoke_confirm_action_str}
                                                    </button>
                                                </form>
                                            </details>
                                        </td>
                                    </tr>
                                }
                            </tbody>
                        </table>
                    </div>
                }
            </div>
        });
    })
}

#[cfg(test)]
mod tests {
    use super::token_list;
    use crate::livecell::fly::http::words::Words;
    use crate::livecell::fly::FlyAccounts;
    use kxed_livecell::fly::account::{
        AccountError, AccountProfile, AccountService, AccountTenant, ApiTokenSummary,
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
    fn token_list_renders_empty_cta_name_cell_tabindex_and_submit_guard() {
        let accounts =
            FlyAccounts::new("/account", "/admin", Arc::new(DummyService)).expect("valid accounts");
        let zh = Words::chinese();

        let empty_rendered = token_list(&accounts, &zh, &[], "csrf-tok", None);
        let empty_html = empty_rendered.as_str();
        assert!(empty_html.contains("kxed-empty"), "{empty_html}");
        assert!(
            empty_html.contains(r##"href="#kxed-fly-pat-name""##),
            "{empty_html}"
        );
        assert!(empty_html.contains("创建第一个令牌"), "{empty_html}");

        let token = ApiTokenSummary {
            id: "tok-1".to_owned(),
            name: "very-long-continuous-token-name-without-spaces-for-truncation".to_owned(),
            abilities: vec!["*".to_owned()],
            created_at: 1_700_000_000,
            last_used_at: None,
            expires_at: 1_702_592_000,
        };
        let list_rendered = token_list(&accounts, &zh, &[token], "csrf-tok", None);
        let list_html = list_rendered.as_str();
        assert!(list_html.contains("kxed-fly-pat-name-cell"), "{list_html}");
        assert!(
            list_html.contains(
                r#"title="very-long-continuous-token-name-without-spaces-for-truncation""#
            ),
            "{list_html}"
        );
        assert!(
            list_html.contains(r#"class="kxed-fly-pat-table-wrap" tabindex="0""#),
            "{list_html}"
        );
        assert!(
            list_html.contains(r#"data-kxed-submit-guard="true""#),
            "{list_html}"
        );
    }
}
