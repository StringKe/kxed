use super::list::{hidden_input, token_list};
use super::select::expiry_select;
use super::PageView;
use crate::livecell::fly::http::status;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::elements::{
    HtmlA, HtmlButton, HtmlCode, HtmlDiv, HtmlFieldset, HtmlForm, HtmlH2, HtmlInput, HtmlLabel,
    HtmlLegend, HtmlP, HtmlSection, ToHtml,
};
use kxed_livecell::fly::account::{
    expiry_choices, AccountPage, AccountProfile, ApiTokenService, ApiTokenSummary, IssuedApiToken,
    MAX_API_TOKEN_NAME_CHARS,
};
use kxed_livecell::sdui::{Alert, Code, Select};
use kxed_livecell::{AssetSource, Assets, Html as Content, MessageArg, Style, Viewer};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

pub(in crate::livecell::fly::http) fn profile_card(
    accounts: &FlyAccounts,
    words: &Words,
    return_to: Option<&str>,
) -> Content {
    let t = |key: &str| words.t(key);
    let href = tokens_url(accounts, return_to);
    HtmlDiv::new()
        .class("kxed-account-form")
        .child(HtmlH2::new().child(Content::text(&t("fly-api-tokens-title"))))
        .child(
            HtmlP::new()
                .class("kxed-account-note")
                .child(Content::text(&t("fly-api-tokens-profile-note"))),
        )
        .child(
            HtmlDiv::new().class("kxed-account-actions").child(
                HtmlA::new()
                    .class("kxed-button kxed-color-default")
                    .href(href)
                    .child(Content::text(&t("fly-api-tokens-manage"))),
            ),
        )
        .to_html()
}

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
    profile: &AccountProfile,
    tokens: &[ApiTokenSummary],
    csrf: &str,
    view: &PageView<'_>,
) -> AccountPage {
    let t = |key: &str| words.t(key);
    let mut page =
        status::blank(words, "fly-api-tokens-title").subheading(t("fly-api-tokens-subheading"));
    if let Ok(installed) = accounts.installed() {
        for tag in &installed.layout_head {
            page = page.head(tag.clone());
        }
    }
    let livecell_assets = Assets::livecell();
    for (file, logical_path) in [
        ("motion.css", "assets/motion.css"),
        ("collections.css", "assets/collections.css"),
    ] {
        if let Some(css) = livecell_assets.file(file) {
            page = page.style(Style {
                source: AssetSource::File {
                    logical_path,
                    content: css,
                },
            });
        }
    }
    let select_sample = Select::make("expires_in_days").render();
    page = status::attach_styles(page, &select_sample);
    let impersonating = viewer.impersonator().is_some();
    if impersonating {
        let name = match profile.display_name.trim() {
            "" => profile.identifier(),
            _ => &profile.display_name,
        };
        page = status::impersonating(page, words, name, accounts.path("stop-impersonating"));
        page = status::with(
            page,
            Alert::warning(t("fly-api-tokens-impersonation-forbidden")).render(),
        );
    }
    if let Some(error) = view.error {
        page = status::with(page, Alert::error(t(error.message_key())).render());
    } else if let Some(notice) = view.notice {
        page = status::with_notice(page, words, notice);
    }
    if let Some(issued) = view.newly_issued {
        page = status::with(page, reveal_block(words, issued));
    }
    let list_html = token_list(accounts, words, tokens, csrf, view.return_to);
    page = status::attach_styles(page, &list_html);
    page = page
        .user(&profile.display_name, profile.identifier())
        .card(
            t("fly-api-tokens-create-heading"),
            issue_form(accounts, words, csrf, impersonating, view),
        )
        .card(t("fly-api-tokens-list-heading"), list_html);
    let back_href = match view.return_to.and_then(|path| accounts.return_path(path)) {
        Some(path) => format!(
            "{}?return_to={}",
            accounts.path("profile"),
            utf8_percent_encode(&path, NON_ALPHANUMERIC)
        ),
        None => accounts.path("profile"),
    };
    let supports_password = accounts
        .service()
        .map(|service| service.supports_password())
        .unwrap_or(true);
    let nav = status::account_nav(
        accounts,
        words,
        status::AccountSection::Tokens,
        view.return_to,
        supports_password,
    );
    page.nav(nav)
        .workspace(back_href, t("fly-api-tokens-back-to-account"))
}

fn reveal_block(words: &Words, issued: &IssuedApiToken) -> Content {
    let t = |key: &str| words.t(key);
    let warning = Alert::warning(t("fly-api-tokens-reveal-title"))
        .description(t("fly-api-tokens-reveal-warning"))
        .render();
    let code = Code::block(issued.plain_token.clone())
        .copyable()
        .copy_label(t("fly-api-tokens-copy"))
        .render();
    HtmlSection::new()
        .class("kxed-fly-pat-reveal")
        .attr("role", "status")
        .child(warning)
        .child(code)
        .to_html()
}

fn issue_form(
    accounts: &FlyAccounts,
    words: &Words,
    csrf: &str,
    impersonating: bool,
    view: &PageView<'_>,
) -> Content {
    let t = |key: &str| words.t(key);
    let catalog = accounts.api_tokens_catalog().unwrap_or(&[]);
    let choices = expiry_choices(accounts.max_expiry_days());
    let mut form = HtmlForm::new()
        .attr("method", "post")
        .attr("action", accounts.path("tokens"))
        .class("kxed-fly-pat-form")
        .child(HtmlH2::new().child(Content::text(&t("fly-api-tokens-create-heading"))))
        .child(hidden_input("csrf", csrf));
    if let Some(return_to) = view.return_to.and_then(|path| accounts.return_path(path)) {
        form = form.child(hidden_input("return_to", &return_to));
    }
    let mut name_input = HtmlInput::new()
        .class("kxed-input")
        .r#type("text")
        .attr("id", "kxed-fly-pat-name")
        .attr("name", "name")
        .attr("value", &view.draft.name)
        .attr("maxlength", MAX_API_TOKEN_NAME_CHARS.to_string())
        .attr("autocomplete", "off")
        .attr("required", "");
    if impersonating {
        name_input = name_input.attr("disabled", "");
    }
    let name_field = HtmlDiv::new()
        .class("kxed-field")
        .child(
            HtmlLabel::new()
                .class("kxed-label")
                .attr("for", "kxed-fly-pat-name")
                .child(Content::text(&t("fly-api-tokens-name"))),
        )
        .child(HtmlDiv::new().class("kxed-input-wrap").child(name_input));

    let abilities_block = if catalog.is_empty() {
        HtmlP::new()
            .class("kxed-account-note")
            .child(Content::text(&t("fly-api-tokens-abilities-full-hint")))
            .to_html()
    } else {
        HtmlFieldset::new()
            .class("kxed-fly-pat-abilities")
            .child(HtmlLegend::new().child(Content::text(&t("fly-api-tokens-abilities"))))
            .child(
                HtmlP::new()
                    .class("kxed-account-note")
                    .child(Content::text(&t("fly-api-tokens-abilities-optional-hint"))),
            )
            .children(catalog.iter().enumerate().map(|(index, ability)| {
                let id = format!("kxed-fly-pat-ability-{index}");
                let mut input = HtmlInput::new()
                    .class("kxed-checkbox")
                    .r#type("checkbox")
                    .attr("id", &id)
                    .attr("name", "abilities")
                    .attr("value", &ability.code);
                if view.draft.abilities.contains(&ability.code) {
                    input = input.attr("checked", "");
                }
                if impersonating {
                    input = input.attr("disabled", "");
                }
                let head = HtmlDiv::new()
                    .class("kxed-fly-pat-ability-head")
                    .child(
                        HtmlLabel::new()
                            .attr("for", &id)
                            .child(Content::text(&ability.label)),
                    )
                    .child(
                        HtmlCode::new()
                            .class("kxed-code")
                            .child(Content::text(&ability.code)),
                    );
                let mut body = HtmlDiv::new()
                    .class("kxed-fly-pat-ability-body")
                    .child(head);
                if !ability.description.is_empty() {
                    body = body.child(
                        HtmlP::new()
                            .class("kxed-fly-pat-ability-desc")
                            .child(Content::text(&ability.description)),
                    );
                }
                HtmlDiv::new()
                    .class("kxed-fly-pat-ability")
                    .child(input)
                    .child(body)
                    .to_html()
            }))
            .to_html()
    };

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
    let select = expiry_select(
        &expires_label,
        &view.draft.expires_in_days.to_string(),
        &expiry_options,
        impersonating,
    );
    let expiry_field = HtmlDiv::new()
        .class("kxed-field")
        .child(
            HtmlLabel::new()
                .class("kxed-label")
                .attr("for", "kxed-fly-pat-expiry")
                .child(Content::text(&expires_label)),
        )
        .child(select);

    let mut submit = HtmlButton::new()
        .r#type("submit")
        .class("kxed-button kxed-color-primary")
        .child(Content::text(&t("fly-api-tokens-create")));
    if impersonating {
        submit = submit.attr("disabled", "");
    }
    form.child(name_field)
        .child(abilities_block)
        .child(expiry_field)
        .child(submit)
        .to_html()
}
