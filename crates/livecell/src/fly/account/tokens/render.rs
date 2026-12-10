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
        HtmlFieldset::new()
            .class("kxed-fly-pat-abilities")
            .child(HtmlLegend::new().child(Html::text(&t("fly-api-tokens-abilities"))))
            .child(
                HtmlP::new()
                    .class("kxed-account-note")
                    .child(Html::text(&t("fly-api-tokens-abilities-optional-hint"))),
            )
            .children(page.abilities.iter().enumerate().map(|(index, ability)| {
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
                        HtmlLabel::new()
                            .attr("for", &input_id)
                            .child(Html::text(&ability.label)),
                    )
                    .child(
                        HtmlCode::new()
                            .class("kxed-code")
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
                HtmlDiv::new()
                    .class("kxed-fly-pat-ability")
                    .child(checkbox)
                    .child(body)
                    .to_html()
            }))
            .to_html()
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

    let form = HtmlForm::new()
        .class("kxed-fly-pat-form")
        .data("livecell-submit", ACTION_ISSUE)
        .child(name_field)
        .child(abilities_block)
        .child(expiry_field)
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
