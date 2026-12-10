use super::list::{hidden_input, token_list};
use super::select::expiry_select;
use super::PageView;
use crate::livecell::fly::http::status;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::elements::{
    HtmlButton, HtmlCode, HtmlDiv, HtmlFieldset, HtmlForm, HtmlH2, HtmlInput, HtmlLabel,
    HtmlLegend, HtmlP, HtmlSection, HtmlSpan, ToHtml,
};
use kxed_livecell::fly::account::{
    expiry_choices, render_mcp_guide, AbilityOption, AccountPage, AccountProfile, ApiTokenService,
    ApiTokenSummary, IssuedApiToken, MAX_API_TOKEN_NAME_CHARS,
};
use kxed_livecell::sdui::{Alert, Code};
use kxed_livecell::{Html as Content, MessageArg, Viewer};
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
    let subheading_key = if accounts.api_tokens_catalog().unwrap_or(&[]).is_empty() {
        "fly-api-tokens-subheading-full"
    } else {
        "fly-api-tokens-subheading"
    };
    let mut page =
        status::blank(words, "fly-api-tokens-title").subheading(t(subheading_key));
    let impersonating = viewer.impersonator().is_some();
    if impersonating {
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
    page = page
        .card(
            t("fly-api-tokens-create-heading"),
            issue_form(accounts, words, csrf, impersonating, view),
        )
        .card(t("fly-api-tokens-list-heading"), list_html);
    if let Some(guide) = accounts.mcp_guide() {
        let lang = words.locale().to_string();
        page = page.card(guide.resolved_title(&lang), render_mcp_guide(guide, &lang));
    }
    for (title, html) in accounts.tokens_extra_cards() {
        page = page.card(title.clone(), html.clone());
    }
    page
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
    let dismiss = HtmlDiv::new()
        .class("kxed-fly-pat-reveal-actions")
        .child(
            HtmlButton::new()
                .r#type("button")
                .class("kxed-button kxed-button-outlined")
                .attr("data-kxed-size", "sm")
                .attr("data-kxed-dismiss-target", ".kxed-fly-pat-reveal")
                .child(Content::text(&t("fly-api-tokens-dismiss"))),
        );
    HtmlSection::new()
        .class("kxed-fly-pat-reveal")
        .attr("role", "status")
        .child(warning)
        .child(code)
        .child(dismiss)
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
        .attr(
            "placeholder",
            words.t_or(
                "fly-api-tokens-name-placeholder",
                "例如：Claude MCP、CI 部署脚本",
                "e.g. Claude MCP, CI deploy script",
            ),
        )
        .attr("autocomplete", "off")
        .attr("data-1p-ignore", "true")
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
        let select_all_label = t("fly-api-tokens-select-all");
        let deselect_all_label = t("fly-api-tokens-deselect-all");
        let other_group_label = t("fly-api-tokens-other-group");
        let has_groups = catalog.iter().any(|a| a.group.is_some());
        let render_ability = |(index, ability): (usize, &AbilityOption)| {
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
                    HtmlSpan::new()
                        .class("kxed-fly-pat-ability-label")
                        .child(Content::text(&ability.label)),
                )
                .child(
                    HtmlCode::new()
                        .class("kxed-fly-pat-ability-code")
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
            HtmlLabel::new()
                .class("kxed-fly-pat-ability")
                .attr("for", &id)
                .child(input)
                .child(body)
                .to_html()
        };
        let make_toggle = |all_selected: bool| {
            let mut btn = HtmlButton::new()
                .r#type("button")
                .class("kxed-button kxed-button-ghost kxed-button-xs kxed-fly-pat-group-toggle")
                .data("kxed-pat-group-toggle", "true")
                .data("label-select-all", &select_all_label)
                .data("label-deselect-all", &deselect_all_label)
                .aria("pressed", if all_selected { "true" } else { "false" })
                .child(Content::text(if all_selected {
                    &deselect_all_label
                } else {
                    &select_all_label
                }));
            if impersonating {
                btn = btn.attr("disabled", "");
            }
            btn.to_html()
        };

        let mut fieldset = HtmlFieldset::new()
            .class("kxed-fly-pat-abilities")
            .child(HtmlLegend::new().child(Content::text(&t("fly-api-tokens-abilities"))));

        if has_groups {
            type AbilityGroup<'a> = (Option<&'a str>, Vec<(usize, &'a AbilityOption)>);
            let mut groups: Vec<AbilityGroup<'_>> = Vec::new();
            for (index, ability) in catalog.iter().enumerate() {
                let key = ability.group.as_deref();
                if let Some((_, items)) = groups.iter_mut().find(|(k, _)| *k == key) {
                    items.push((index, ability));
                } else {
                    groups.push((key, vec![(index, ability)]));
                }
            }
            let rendered_groups = groups.into_iter().map(|(group_name, items)| {
                let title = group_name.unwrap_or(&other_group_label);
                let all_selected = !items.is_empty()
                    && items
                        .iter()
                        .all(|(_, a)| view.draft.abilities.contains(&a.code));
                let header = HtmlDiv::new()
                    .class("kxed-fly-pat-ability-group-header")
                    .child(
                        HtmlSpan::new()
                            .class("kxed-fly-pat-ability-group-title")
                            .child(Content::text(title)),
                    )
                    .child(make_toggle(all_selected));
                let grid = HtmlDiv::new()
                    .class("kxed-fly-pat-ability-grid")
                    .children(items.into_iter().map(&render_ability));
                HtmlDiv::new()
                    .class("kxed-fly-pat-ability-group")
                    .child(header)
                    .child(grid)
                    .to_html()
            });
            fieldset = fieldset
                .child(
                    HtmlP::new()
                        .class("kxed-account-note")
                        .child(Content::text(&t("fly-api-tokens-abilities-optional-hint"))),
                )
                .child(
                    HtmlDiv::new()
                        .class("kxed-fly-pat-ability-groups")
                        .children(rendered_groups),
                );
        } else {
            let all_selected = !catalog.is_empty()
                && catalog
                    .iter()
                    .all(|a| view.draft.abilities.contains(&a.code));
            fieldset = fieldset
                .child(
                    HtmlDiv::new()
                        .class("kxed-fly-pat-abilities-head")
                        .child(
                            HtmlP::new()
                                .class("kxed-account-note")
                                .child(Content::text(&t(
                                    "fly-api-tokens-abilities-optional-hint",
                                ))),
                        )
                        .child(make_toggle(all_selected)),
                )
                .child(
                    HtmlDiv::new()
                        .class("kxed-fly-pat-ability-grid")
                        .children(catalog.iter().enumerate().map(&render_ability)),
                );
        }
        fieldset.to_html()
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
    let fields = HtmlDiv::new()
        .class("kxed-fly-pat-inline-fields")
        .child(name_field)
        .child(expiry_field);
    if catalog.is_empty() {
        form.child(fields).child(submit).to_html()
    } else {
        form.child(fields)
            .child(abilities_block)
            .child(submit)
            .to_html()
    }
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
        let html = rendered.__rendered();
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
        let html = rendered.__rendered();
        assert!(
            html.contains(r#"data-kxed-dismiss-target=".kxed-fly-pat-reveal""#),
            "{html}"
        );
        assert!(html.contains("我已保存"), "{html}");
    }
}
