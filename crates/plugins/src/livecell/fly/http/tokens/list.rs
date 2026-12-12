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
        sink.buf.push_static("<div class=\"kxed-account-form\"><h2>");
        sink.buf.push_escaped(&t("fly-api-tokens-list-heading"));
        sink.buf.push_static("</h2>");
        if tokens.is_empty() {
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
        } else {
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
            sink.buf.push_static(
                "<div class=\"kxed-fly-pat-table-wrap\" tabindex=\"0\"><table class=\"kxed-fly-pat-table\"><thead><tr>",
            );
            for key in cols {
                sink.buf.push_static("<th>");
                sink.buf.push_escaped(&t(key));
                sink.buf.push_static("</th>");
            }
            sink.buf.push_static("</tr></thead><tbody>");
            let revoke_action = accounts.path("tokens/revoke");
            let back = return_to.and_then(|path| accounts.return_path(path));
            let revoke_label = t("fly-api-tokens-revoke");
            let revoke_confirm = t("fly-api-tokens-revoke-confirm");
            let revoke_confirm_action = t("fly-api-tokens-revoke-confirm-action");
            let never_used_label = t("fly-api-tokens-never-used");
            let full_access_label = t("fly-api-tokens-full-access");
            for token in tokens {
                sink.buf
                    .push_static("<tr><td class=\"kxed-fly-pat-name-cell\" title=\"");
                sink.buf.push_attr_escaped(&token.name);
                sink.buf.push_static("\">");
                sink.buf.push_escaped(&token.name);
                sink.buf.push_static("</td>");
                if show_abilities {
                    sink.buf
                        .push_static("<td><div class=\"kxed-fly-pat-badges\">");
                    for code in &token.abilities {
                        let (label, color) = if code == "*" {
                            (full_access_label.clone(), Color::Primary)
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
                    sink.buf.push_static("</div></td>");
                }
                sink.buf.push_static("<td class=\"kxed-fly-pat-meta\">");
                render_timestamp_in_tz(token.created_at, tz).render_to(sink);
                sink.buf
                    .push_static("</td><td class=\"kxed-fly-pat-meta\">");
                match token.last_used_at {
                    Some(ts) => render_timestamp_in_tz(ts, tz).render_to(sink),
                    None => {
                        sink.buf.push_static("<span class=\"kxed-fly-pat-meta\">");
                        sink.buf.push_escaped(&never_used_label);
                        sink.buf.push_static("</span>");
                    }
                }
                sink.buf
                    .push_static("</td><td class=\"kxed-fly-pat-meta\">");
                render_timestamp_in_tz(token.expires_at, tz).render_to(sink);
                sink.buf.push_static(
                    "</td><td class=\"kxed-fly-pat-actions-cell\"><details class=\"kxed-fly-pat-details\"><summary class=\"kxed-button kxed-button-outlined kxed-color-danger\" data-kxed-size=\"sm\">",
                );
                sink.buf.push_escaped(&revoke_label);
                sink.buf.push_static("</summary><p>");
                sink.buf.push_escaped(&revoke_confirm);
                sink.buf
                    .push_static("</p><form method=\"post\" action=\"");
                sink.buf.push_attr_escaped(&revoke_action);
                sink.buf
                    .push_static("\" data-kxed-submit-guard=\"true\">");
                write_hidden_input("csrf", csrf, sink);
                write_hidden_input("token_id", &token.id, sink);
                if let Some(back) = back.as_deref() {
                    write_hidden_input("return_to", back, sink);
                }
                sink.buf.push_static(
                    "<button type=\"submit\" class=\"kxed-button kxed-color-danger\" data-kxed-size=\"sm\">",
                );
                sink.buf.push_escaped(&revoke_confirm_action);
                sink.buf
                    .push_static("</button></form></details></td></tr>");
            }
            sink.buf.push_static("</tbody></table></div>");
        }
        sink.buf.push_static("</div>");
    })
}

pub(super) fn write_hidden_input(name: &str, value: &str, sink: &mut RenderSink<'_>) {
    sink.buf.push_static("<input type=\"hidden\" name=\"");
    sink.buf.push_attr_escaped(name);
    sink.buf.push_static("\" value=\"");
    sink.buf.push_attr_escaped(value);
    sink.buf.push_static("\">");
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
