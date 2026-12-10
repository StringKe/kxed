use super::super::page::{
    ApiTokensPage, ACTION_ASK_REVOKE, ACTION_CANCEL_REVOKE, ACTION_CONFIRM_REVOKE, ACTION_RETRY,
};
use super::super::ApiTokenSummary;
use super::format_timestamp;
use crate::sdui::elements::{
    HtmlDiv, HtmlH2, HtmlP, HtmlSection, HtmlSpan, HtmlTable, HtmlTbody, HtmlTd, HtmlTh, HtmlThead,
    HtmlTr, ToHtml,
};
use crate::sdui::{Alert, Badge, Button, Color, EmptyState, Html, RenderCtx, SchemaRender, Size};
use serde_json::json;

pub(super) fn list_card(page: &ApiTokensPage, ctx: &RenderCtx<'_>) -> Html {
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
