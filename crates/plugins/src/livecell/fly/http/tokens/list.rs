use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::elements::{
    HtmlButton, HtmlDetails, HtmlDiv, HtmlForm, HtmlH2, HtmlInput, HtmlP, HtmlSpan, HtmlSummary,
    HtmlTable, HtmlTbody, HtmlTd, HtmlTh, HtmlThead, HtmlTr, ToHtml,
};
use kxed_livecell::fly::account::{format_timestamp_in_tz, ApiTokenSummary};
use kxed_livecell::sdui::{Badge, Color, EmptyState, Link, Schema, Size};
use kxed_livecell::Html as Content;

pub(super) fn token_list(
    accounts: &FlyAccounts,
    words: &Words,
    tokens: &[ApiTokenSummary],
    csrf: &str,
    return_to: Option<&str>,
) -> Content {
    let t = |key: &str| words.t(key);
    let is_paused = accounts.token_issuance_paused_reason().is_some();
    let body = if tokens.is_empty() {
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
        empty.render()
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
        let head = HtmlThead::new().child(
            HtmlTr::new().children(
                cols.into_iter()
                    .map(|key| HtmlTh::new().child(Content::text(&t(key))).to_html()),
            ),
        );
        let rows = tokens.iter().map(|token| {
            let last_used = token.last_used_at.map_or_else(
                || {
                    HtmlSpan::new()
                        .class("kxed-fly-pat-meta")
                        .child(Content::text(&t("fly-api-tokens-never-used")))
                        .to_html()
                },
                |ts| format_timestamp_in_tz(ts, tz),
            );
            let mut revoke_form = HtmlForm::new()
                .attr("method", "post")
                .attr("action", accounts.path("tokens/revoke"))
                .attr("data-kxed-submit-guard", "true")
                .child(hidden_input("csrf", csrf))
                .child(hidden_input("token_id", &token.id));
            if let Some(back) = return_to.and_then(|path| accounts.return_path(path)) {
                revoke_form = revoke_form.child(hidden_input("return_to", &back));
            }
            revoke_form = revoke_form.child(
                HtmlButton::new()
                    .r#type("submit")
                    .class("kxed-button kxed-color-danger")
                    .attr("data-kxed-size", "sm")
                    .child(Content::text(&t("fly-api-tokens-revoke-confirm-action"))),
            );
            let details = HtmlDetails::new()
                .class("kxed-fly-pat-details")
                .child(
                    HtmlSummary::new()
                        .class("kxed-button kxed-button-outlined kxed-color-danger")
                        .attr("data-kxed-size", "sm")
                        .child(Content::text(&t("fly-api-tokens-revoke"))),
                )
                .child(HtmlP::new().child(Content::text(&t("fly-api-tokens-revoke-confirm"))))
                .child(revoke_form);
            let mut row = HtmlTr::new().child(
                HtmlTd::new()
                    .class("kxed-fly-pat-name-cell")
                    .attr("title", &token.name)
                    .child(Content::text(&token.name)),
            );
            if show_abilities {
                let badges = HtmlDiv::new().class("kxed-fly-pat-badges").children(
                    token.abilities.iter().map(|code| {
                        let (label, color) = if code == "*" {
                            (t("fly-api-tokens-full-access"), Color::Primary)
                        } else {
                            let label = catalog
                                .iter()
                                .find(|item| item.code == *code)
                                .map_or_else(|| code.clone(), |item| item.label.clone());
                            (label, Color::Default)
                        };
                        Badge::make(label).color(color).size(Size::Sm).render()
                    }),
                );
                row = row.child(HtmlTd::new().child(badges.to_html()));
            }
            row.child(
                HtmlTd::new()
                    .class("kxed-fly-pat-meta")
                    .child(format_timestamp_in_tz(token.created_at, tz)),
            )
            .child(HtmlTd::new().class("kxed-fly-pat-meta").child(last_used))
            .child(
                HtmlTd::new()
                    .class("kxed-fly-pat-meta")
                    .child(format_timestamp_in_tz(token.expires_at, tz)),
            )
            .child(
                HtmlTd::new()
                    .class("kxed-fly-pat-actions-cell")
                    .child(details.to_html()),
            )
            .to_html()
        });
        HtmlDiv::new()
            .class("kxed-fly-pat-table-wrap")
            .attr("tabindex", "0")
            .child(
                HtmlTable::new()
                    .class("kxed-fly-pat-table")
                    .child(head)
                    .child(HtmlTbody::new().children(rows)),
            )
            .to_html()
    };
    HtmlDiv::new()
        .class("kxed-account-form")
        .child(HtmlH2::new().child(Content::text(&t("fly-api-tokens-list-heading"))))
        .child(body)
        .to_html()
}

pub(super) fn hidden_input(name: &str, value: &str) -> Content {
    HtmlInput::new()
        .r#type("hidden")
        .attr("name", name)
        .attr("value", value)
        .to_html()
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
        let empty_html = empty_rendered.__rendered();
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
        let list_html = list_rendered.__rendered();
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
