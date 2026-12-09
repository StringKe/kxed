use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::elements::{
    HtmlButton, HtmlDetails, HtmlDiv, HtmlForm, HtmlH2, HtmlInput, HtmlP, HtmlSpan, HtmlSummary,
    HtmlTable, HtmlTbody, HtmlTd, HtmlTh, HtmlThead, HtmlTr, ToHtml,
};
use kxed_livecell::fly::account::{format_timestamp, ApiTokenSummary};
use kxed_livecell::sdui::{Badge, Color, EmptyState, Size};
use kxed_livecell::Html as Content;

pub(super) fn token_list(
    accounts: &FlyAccounts,
    words: &Words,
    tokens: &[ApiTokenSummary],
    csrf: &str,
    return_to: Option<&str>,
) -> Content {
    let t = |key: &str| words.t(key);
    let body = if tokens.is_empty() {
        EmptyState::make()
            .title(t("fly-api-tokens-empty"))
            .description(t("fly-api-tokens-empty-description"))
            .render()
    } else {
        let catalog = accounts.api_tokens_catalog().unwrap_or(&[]);
        let cols = [
            "fly-api-tokens-name",
            "fly-api-tokens-abilities",
            "fly-api-tokens-created-at",
            "fly-api-tokens-last-used-at",
            "fly-api-tokens-expires-at",
            "fly-api-tokens-actions",
        ];
        let head = HtmlThead::new().child(
            HtmlTr::new().children(
                cols.into_iter()
                    .map(|key| HtmlTh::new().child(Content::text(&t(key))).to_html()),
            ),
        );
        let rows = tokens.iter().map(|token| {
            let badges =
                HtmlDiv::new()
                    .class("kxed-fly-pat-badges")
                    .children(token.abilities.iter().map(|code| {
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
                    }));
            let last_used = token.last_used_at.map_or_else(
                || {
                    HtmlSpan::new()
                        .class("kxed-fly-pat-meta")
                        .child(Content::text(&t("fly-api-tokens-never-used")))
                        .to_html()
                },
                format_timestamp,
            );
            let mut revoke_form = HtmlForm::new()
                .attr("method", "post")
                .attr("action", accounts.path("tokens/revoke"))
                .child(hidden_input("csrf", csrf))
                .child(hidden_input("token_id", &token.id));
            if let Some(back) = return_to.and_then(|path| accounts.return_path(path)) {
                revoke_form = revoke_form.child(hidden_input("return_to", &back));
            }
            revoke_form = revoke_form.child(
                HtmlButton::new()
                    .r#type("submit")
                    .class("kxed-button kxed-color-danger")
                    .child(Content::text(&t("fly-api-tokens-revoke-confirm-action"))),
            );
            let details = HtmlDetails::new()
                .class("kxed-fly-pat-details")
                .child(
                    HtmlSummary::new()
                        .class("kxed-button kxed-color-danger")
                        .child(Content::text(&t("fly-api-tokens-revoke"))),
                )
                .child(HtmlP::new().child(Content::text(&t("fly-api-tokens-revoke-confirm"))))
                .child(revoke_form);
            HtmlTr::new()
                .child(HtmlTd::new().child(Content::text(&token.name)))
                .child(HtmlTd::new().child(badges.to_html()))
                .child(
                    HtmlTd::new()
                        .class("kxed-fly-pat-meta")
                        .child(format_timestamp(token.created_at)),
                )
                .child(HtmlTd::new().class("kxed-fly-pat-meta").child(last_used))
                .child(
                    HtmlTd::new()
                        .class("kxed-fly-pat-meta")
                        .child(format_timestamp(token.expires_at)),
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
