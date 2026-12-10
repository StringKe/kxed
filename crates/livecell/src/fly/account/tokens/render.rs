use super::page::{
    ApiTokensPage, ACTION_ASK_REVOKE, ACTION_CANCEL_REVOKE, ACTION_CONFIRM_REVOKE,
    ACTION_DISMISS_TOKEN, ACTION_ISSUE, ACTION_RETRY,
};
use super::{expiry_choices, ApiTokenSummary, IssuedApiToken, MAX_API_TOKEN_NAME_CHARS};
use crate::sdui::elements::{
    HtmlButton, HtmlCode, HtmlDiv, HtmlFieldset, HtmlForm, HtmlH1, HtmlH2, HtmlInput, HtmlLabel,
    HtmlLegend, HtmlP, HtmlSection, HtmlSpan, HtmlTable, HtmlTbody, HtmlTd, HtmlTh, HtmlThead,
    HtmlTime, HtmlTr, ToHtml,
};
use crate::sdui::fields::select_panel::simple::{SimpleOption, SimpleSelect};
use crate::sdui::widgets::iso_utc;
use crate::sdui::{
    Alert, Badge, Button, Code, Color, EmptyState, Html, MessageArg, RenderCtx, SchemaRender, Size,
};
use serde_json::json;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(super) fn page(page: &ApiTokensPage, ctx: &RenderCtx<'_>) -> Html {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let mut root = HtmlDiv::new().class("kxed-fly-pat").child(
        HtmlDiv::new()
            .class("kxed-fly-pat-header")
            .child(
                HtmlH1::new()
                    .class("kxed-fly-pat-heading")
                    .child(Html::text(&t("fly-api-tokens-title"))),
            )
            .child(
                HtmlP::new()
                    .class("kxed-fly-pat-subheading")
                    .child(Html::text(&t("fly-api-tokens-subheading"))),
            ),
    );
    if page.impersonating {
        root = root.child(ctx.render(Alert::warning(t("fly-api-tokens-impersonation-forbidden"))));
    }
    if let Some(issued) = &page.newly_issued {
        root = root.child(reveal_card(ctx, issued));
    }
    if let Some(error) = page.form_error {
        root = root.child(ctx.render(Alert::error(t(error.message_key()))));
    }
    root = root
        .child(issue_card(page, ctx))
        .child(list_card(page, ctx));
    root.to_html()
}

fn reveal_card(ctx: &RenderCtx<'_>, issued: &IssuedApiToken) -> Html {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let warning = Alert::warning(t("fly-api-tokens-reveal-title"))
        .description(t("fly-api-tokens-reveal-warning"));
    let code = Code::block(issued.plain_token.clone())
        .copyable()
        .copy_label(t("fly-api-tokens-copy"));
    let dismiss = Button::make(t("fly-api-tokens-dismiss"))
        .size(Size::Sm)
        .action(ACTION_DISMISS_TOKEN.to_owned());
    HtmlSection::new()
        .class("kxed-fly-pat-reveal")
        .attr("role", "status")
        .child(ctx.render(warning))
        .child(ctx.render(code))
        .child(
            HtmlDiv::new()
                .class("kxed-fly-pat-reveal-actions")
                .child(ctx.render(dismiss)),
        )
        .to_html()
}

fn issue_card(page: &ApiTokensPage, ctx: &RenderCtx<'_>) -> Html {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let max_days = page.service.max_expiry_days();
    let choices = expiry_choices(max_days);
    let mut name_input = HtmlInput::new()
        .class("kxed-input")
        .r#type("text")
        .attr("id", "kxed-fly-pat-name")
        .attr("name", "name")
        .attr("value", &page.name)
        .attr("placeholder", t("fly-api-tokens-name-placeholder"))
        .attr("maxlength", MAX_API_TOKEN_NAME_CHARS.to_string())
        .attr("autocomplete", "off")
        .attr("data-1p-ignore", "true")
        .data("livecell-model", "field:name");
    if page.impersonating {
        name_input = name_input.attr("disabled", "");
    }
    let name_field = HtmlDiv::new()
        .class("kxed-field")
        .child(
            HtmlLabel::new()
                .class("kxed-label")
                .attr("for", "kxed-fly-pat-name")
                .child(Html::text(&t("fly-api-tokens-name"))),
        )
        .child(HtmlDiv::new().class("kxed-input-wrap").child(name_input));

    let abilities_block = if page.abilities.is_empty() {
        HtmlP::new()
            .class("kxed-account-note")
            .child(Html::text(&t("fly-api-tokens-abilities-full-hint")))
            .to_html()
    } else {
        let select_all_label = t("fly-api-tokens-select-all");
        let deselect_all_label = t("fly-api-tokens-deselect-all");
        let other_group_label = t("fly-api-tokens-other-group");
        let has_groups = page.abilities.iter().any(|a| a.group.is_some());
        let render_ability = |(index, ability): (usize, &super::AbilityOption)| {
            let input_id = format!("kxed-fly-pat-ability-{index}");
            let mut checkbox = HtmlInput::new()
                .class("kxed-checkbox")
                .r#type("checkbox")
                .attr("id", &input_id)
                .attr("name", "abilities")
                .attr("value", &ability.code)
                .data("livecell-model", "field:abilities")
                .data("livecell-value", "array")
                .data("livecell-events", "change");
            if page.selected_abilities.contains(&ability.code) {
                checkbox = checkbox.attr("checked", "");
            }
            if page.impersonating {
                checkbox = checkbox.attr("disabled", "");
            }
            let head = HtmlDiv::new()
                .class("kxed-fly-pat-ability-head")
                .child(
                    HtmlSpan::new()
                        .class("kxed-fly-pat-ability-label")
                        .child(Html::text(&ability.label)),
                )
                .child(
                    HtmlCode::new()
                        .class("kxed-fly-pat-ability-code")
                        .child(Html::text(&ability.code)),
                );
            let mut body = HtmlDiv::new()
                .class("kxed-fly-pat-ability-body")
                .child(head);
            if !ability.description.is_empty() {
                body = body.child(
                    HtmlP::new()
                        .class("kxed-fly-pat-ability-desc")
                        .child(Html::text(&ability.description)),
                );
            }
            HtmlLabel::new()
                .class("kxed-fly-pat-ability")
                .attr("for", &input_id)
                .child(checkbox)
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
                .child(Html::text(if all_selected {
                    &deselect_all_label
                } else {
                    &select_all_label
                }));
            if page.impersonating {
                btn = btn.attr("disabled", "");
            }
            btn.to_html()
        };

        let mut fieldset = HtmlFieldset::new()
            .class("kxed-fly-pat-abilities")
            .child(HtmlLegend::new().child(Html::text(&t("fly-api-tokens-abilities"))));

        if has_groups {
            type AbilityGroup<'a> = (Option<&'a str>, Vec<(usize, &'a super::AbilityOption)>);
            let mut groups: Vec<AbilityGroup<'_>> = Vec::new();
            for (index, ability) in page.abilities.iter().enumerate() {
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
                        .all(|(_, a)| page.selected_abilities.contains(&a.code));
                let header = HtmlDiv::new()
                    .class("kxed-fly-pat-ability-group-header")
                    .child(
                        HtmlSpan::new()
                            .class("kxed-fly-pat-ability-group-title")
                            .child(Html::text(title)),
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
                        .child(Html::text(&t("fly-api-tokens-abilities-optional-hint"))),
                )
                .child(
                    HtmlDiv::new()
                        .class("kxed-fly-pat-ability-groups")
                        .children(rendered_groups),
                );
        } else {
            let all_selected = !page.abilities.is_empty()
                && page
                    .abilities
                    .iter()
                    .all(|a| page.selected_abilities.contains(&a.code));
            fieldset = fieldset
                .child(
                    HtmlDiv::new()
                        .class("kxed-fly-pat-abilities-head")
                        .child(
                            HtmlP::new()
                                .class("kxed-account-note")
                                .child(Html::text(&t("fly-api-tokens-abilities-optional-hint"))),
                        )
                        .child(make_toggle(all_selected)),
                )
                .child(
                    HtmlDiv::new()
                        .class("kxed-fly-pat-ability-grid")
                        .children(page.abilities.iter().enumerate().map(&render_ability)),
                );
        }
        fieldset.to_html()
    };

    let expires_label = t("fly-api-tokens-expires-in");
    let expiry_options = choices.into_iter().map(|days| {
        let label = crate::fly::i18n::text(
            ctx,
            "fly-api-tokens-expiry-days",
            &[("days", MessageArg::from(i64::from(days)))],
        );
        SimpleOption::new(days.to_string(), label)
    });
    let select = SimpleSelect::new(&expires_label, page.expires_in_days.to_string())
        .id("kxed-fly-pat-expiry")
        .name("expires_in_days")
        .model("field:expires_in_days")
        .disabled_if(page.impersonating)
        .options(expiry_options)
        .render();
    let expiry_field = HtmlDiv::new()
        .class("kxed-field")
        .child(
            HtmlLabel::new()
                .class("kxed-label")
                .attr("for", "kxed-fly-pat-expiry")
                .child(Html::text(&expires_label)),
        )
        .child(select);

    let mut submit = HtmlButton::new()
        .r#type("submit")
        .class("kxed-button kxed-color-primary")
        .child(Html::text(&t("fly-api-tokens-create")));
    if page.impersonating {
        submit = submit.attr("disabled", "");
    }

    let inline_fields = HtmlDiv::new()
        .class("kxed-fly-pat-inline-fields")
        .child(name_field)
        .child(expiry_field);

    let form = HtmlForm::new()
        .class("kxed-fly-pat-form")
        .data("livecell-submit", ACTION_ISSUE)
        .child(inline_fields)
        .child(abilities_block)
        .child(submit);

    HtmlSection::new()
        .class("kxed-fly-pat-card")
        .child(HtmlH2::new().child(Html::text(&t("fly-api-tokens-create-heading"))))
        .child(form)
        .to_html()
}

fn list_card(page: &ApiTokensPage, ctx: &RenderCtx<'_>) -> Html {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let body = if let Some(error) = page.load_error {
        let retry = Button::make(t("fly-try-again")).action(ACTION_RETRY.to_owned());
        HtmlDiv::new()
            .class("kxed-fly-pat-revoke-confirm")
            .child(ctx.render(Alert::error(t(error.message_key()))))
            .child(ctx.render(retry))
            .to_html()
    } else if page.tokens.is_empty() {
        ctx.render(
            EmptyState::make()
                .title(t("fly-api-tokens-empty"))
                .description(t("fly-api-tokens-empty-description")),
        )
    } else {
        token_table(page, ctx)
    };
    HtmlSection::new()
        .class("kxed-fly-pat-card")
        .child(HtmlH2::new().child(Html::text(&t("fly-api-tokens-list-heading"))))
        .child(body)
        .to_html()
}

fn token_table(page: &ApiTokensPage, ctx: &RenderCtx<'_>) -> Html {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let head = HtmlThead::new().child(
        HtmlTr::new()
            .child(HtmlTh::new().child(Html::text(&t("fly-api-tokens-name"))))
            .child(HtmlTh::new().child(Html::text(&t("fly-api-tokens-abilities"))))
            .child(HtmlTh::new().child(Html::text(&t("fly-api-tokens-created-at"))))
            .child(HtmlTh::new().child(Html::text(&t("fly-api-tokens-last-used-at"))))
            .child(HtmlTh::new().child(Html::text(&t("fly-api-tokens-expires-at"))))
            .child(HtmlTh::new().child(Html::text(&t("fly-api-tokens-actions")))),
    );
    let rows = page.tokens.iter().map(|token| token_row(page, ctx, token));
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
}

fn token_row(page: &ApiTokensPage, ctx: &RenderCtx<'_>, token: &ApiTokenSummary) -> Html {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let badges = HtmlDiv::new()
        .class("kxed-fly-pat-badges")
        .children(token.abilities.iter().map(|code| {
            let (label, color) = if code == "*" {
                (t("fly-api-tokens-full-access"), Color::Primary)
            } else {
                let label = page
                    .abilities
                    .iter()
                    .find(|item| item.code == *code)
                    .map_or_else(|| code.clone(), |item| item.label.clone());
                (label, Color::Default)
            };
            ctx.render(Badge::make(label).color(color))
        }));
    let last_used = match token.last_used_at {
        Some(ts) => format_timestamp(ts),
        None => HtmlSpan::new()
            .child(Html::text(&t("fly-api-tokens-never-used")))
            .to_html(),
    };
    let action_cell = if page.confirm_revoke.as_deref() == Some(token.id.as_str()) {
        let confirm = Button::make(t("fly-api-tokens-revoke-confirm-action"))
            .color(Color::Danger)
            .size(Size::Sm)
            .action(ACTION_CONFIRM_REVOKE.to_owned())
            .arguments(vec![json!(token.id)]);
        let cancel = Button::make(t("fly-cancel"))
            .size(Size::Sm)
            .action(ACTION_CANCEL_REVOKE.to_owned());
        HtmlDiv::new()
            .class("kxed-fly-pat-revoke-confirm")
            .child(HtmlP::new().child(Html::text(&t("fly-api-tokens-revoke-confirm"))))
            .child(
                HtmlDiv::new()
                    .class("kxed-fly-pat-revoke-actions")
                    .child(ctx.render(confirm))
                    .child(ctx.render(cancel)),
            )
            .to_html()
    } else {
        ctx.render(
            Button::make(t("fly-api-tokens-revoke"))
                .ghost()
                .color(Color::Danger)
                .size(Size::Sm)
                .action(ACTION_ASK_REVOKE.to_owned())
                .arguments(vec![json!(token.id)]),
        )
    };
    HtmlTr::new()
        .child(HtmlTd::new().child(Html::text(&token.name)))
        .child(HtmlTd::new().child(badges))
        .child(HtmlTd::new().child(format_timestamp(token.created_at)))
        .child(HtmlTd::new().child(last_used))
        .child(HtmlTd::new().child(format_timestamp(token.expires_at)))
        .child(HtmlTd::new().child(action_cell))
        .to_html()
}

/// 将 Unix 秒级时间戳格式化为带 `<time>` 语义标签的本地化时间：
/// 正文不含偏移，由前端 `localTimePlugin` 按个人/浏览器时区改写为 `YYYY-MM-DD HH:mm:ss`，`title` 悬停显示带时区偏移的完整原值。
pub fn format_timestamp(unix_secs: i64) -> Html {
    format_timestamp_in_tz(unix_secs, None)
}

/// 同 [`format_timestamp`]，支持可选 IANA 时区声明（`data-livecell-tz`）。
pub fn format_timestamp_in_tz(unix_secs: i64, tz: Option<&str>) -> Html {
    let time = if unix_secs >= 0 {
        UNIX_EPOCH + Duration::from_secs(unix_secs as u64)
    } else {
        UNIX_EPOCH
            .checked_sub(Duration::from_secs(unix_secs.unsigned_abs()))
            .unwrap_or(SystemTime::UNIX_EPOCH)
    };
    let iso = iso_utc(time);
    let shown = iso.replace('T', " ").trim_end_matches('Z').to_owned();
    let mut el = HtmlTime::new()
        .attr("datetime", &iso)
        .attr("data-livecell-local-time", "datetime")
        .attr("title", &iso)
        .child(Html::text(&shown));
    if let Some(tz) = tz.map(str::trim).filter(|tz| !tz.is_empty()) {
        el = el.attr("data-livecell-tz", tz);
    }
    el.to_html()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fly::account::tokens::{
        AbilityOption, ApiTokenError, ApiTokenService, IssueApiTokenRequest, SharedApiTokenService,
    };
    use crate::sdui::Viewer;
    use std::sync::Arc;

    struct StubTokenService;

    impl ApiTokenService for StubTokenService {
        async fn list(&self, _viewer: &Viewer) -> Result<Vec<ApiTokenSummary>, ApiTokenError> {
            Ok(Vec::new())
        }

        async fn issue(
            &self,
            _viewer: &Viewer,
            _request: IssueApiTokenRequest,
        ) -> Result<IssuedApiToken, ApiTokenError> {
            Err(ApiTokenError::Unavailable)
        }

        async fn revoke(&self, _viewer: &Viewer, _token_id: &str) -> Result<(), ApiTokenError> {
            Ok(())
        }
    }

    #[test]
    fn issue_form_uses_inline_fields_with_and_without_abilities_and_table_wrap_is_focusable() {
        let service = SharedApiTokenService::new(StubTokenService);
        let ctx = RenderCtx::new("tokens", 0);

        for abilities in [
            Arc::from([]),
            Arc::from([AbilityOption::new(
                "orders.read",
                "Read orders",
                "View order records",
            )]),
        ] {
            let mut page_state = ApiTokensPage::new(service.clone(), abilities);
            page_state.tokens.push(ApiTokenSummary {
                id: "tok-1".to_owned(),
                name: "CI bot".to_owned(),
                abilities: vec!["*".to_owned()],
                created_at: 1_700_000_000,
                last_used_at: None,
                expires_at: 1_700_604_800,
            });
            let html = page(&page_state, &ctx).into_string();
            let inline_pos = html
                .find("class=\"kxed-fly-pat-inline-fields\"")
                .expect("inline fields wrapper");
            let name_pos = html
                .find("id=\"kxed-fly-pat-name\"")
                .expect("token name input");
            let expiry_pos = html
                .find("id=\"kxed-fly-pat-expiry\"")
                .expect("token expiry select");
            assert!(
                inline_pos < name_pos && name_pos < expiry_pos,
                "name and expiry should be paired inside inline fields: {html}"
            );
            assert!(
                html.contains("placeholder=\"e.g. Claude MCP, CI deploy script\""),
                "{html}"
            );
            assert!(
                html.contains("class=\"kxed-fly-pat-table-wrap\" tabindex=\"0\""),
                "{html}"
            );
        }
    }
}
