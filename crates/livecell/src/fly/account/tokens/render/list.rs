use super::super::page::{
    ApiTokensPage, ACTION_ASK_REVOKE, ACTION_CANCEL_REVOKE, ACTION_CONFIRM_REVOKE, ACTION_RETRY,
};
use super::super::ApiTokenSummary;
use crate::sdui::{
    render_timestamp, Alert, Badge, Button, Color, EmptyState, RenderCtx, RenderSink, RenderSsr,
    SchemaRender, Size,
};
use serde_json::json;

pub(super) fn list_card(page: &ApiTokensPage, ctx: &RenderCtx<'_>, sink: &mut RenderSink<'_>) {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    sink.buf
        .push_static("<section class=\"kxed-fly-pat-card\"><h2>");
    sink.buf.push_escaped(&t("fly-api-tokens-list-heading"));
    sink.buf.push_static("</h2>");
    if let Some(error) = page.load_error {
        let retry = Button::make(t("fly-try-again")).action(ACTION_RETRY.to_owned());
        sink.buf
            .push_static("<div class=\"kxed-fly-pat-revoke-confirm\">");
        ctx.render(Alert::error(t(error.message_key())), sink);
        ctx.render(retry, sink);
        sink.buf.push_static("</div>");
    } else if page.tokens.is_empty() {
        ctx.render(
            EmptyState::make()
                .title(t("fly-api-tokens-empty"))
                .description(t("fly-api-tokens-empty-description")),
            sink,
        );
    } else {
        token_table(page, ctx, sink);
    }
    sink.buf.push_static("</section>");
}

fn token_table(page: &ApiTokensPage, ctx: &RenderCtx<'_>, sink: &mut RenderSink<'_>) {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    sink.buf
        .push_static("<div class=\"kxed-fly-pat-table-wrap\" tabindex=\"0\"><table class=\"kxed-fly-pat-table\"><thead><tr>");
    for key in [
        "fly-api-tokens-name",
        "fly-api-tokens-abilities",
        "fly-api-tokens-created-at",
        "fly-api-tokens-last-used-at",
        "fly-api-tokens-expires-at",
        "fly-api-tokens-actions",
    ] {
        sink.buf.push_static("<th>");
        sink.buf.push_escaped(&t(key));
        sink.buf.push_static("</th>");
    }
    sink.buf.push_static("</tr></thead><tbody>");
    for token in &page.tokens {
        token_row(page, ctx, token, sink);
    }
    sink.buf.push_static("</tbody></table></div>");
}

fn token_row(
    page: &ApiTokensPage,
    ctx: &RenderCtx<'_>,
    token: &ApiTokenSummary,
    sink: &mut RenderSink<'_>,
) {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    sink.buf.push_static("<tr><td>");
    sink.buf.push_escaped(&token.name);
    sink.buf
        .push_static("</td><td><div class=\"kxed-fly-pat-badges\">");
    for code in &token.abilities {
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
        ctx.render(Badge::make(label).color(color), sink);
    }
    sink.buf.push_static("</div></td><td>");
    render_timestamp(token.created_at).render_to(sink);
    sink.buf.push_static("</td><td>");
    match token.last_used_at {
        Some(ts) => render_timestamp(ts).render_to(sink),
        None => {
            sink.buf.push_static("<span>");
            sink.buf.push_escaped(&t("fly-api-tokens-never-used"));
            sink.buf.push_static("</span>");
        }
    }
    sink.buf.push_static("</td><td>");
    render_timestamp(token.expires_at).render_to(sink);
    sink.buf.push_static("</td><td>");
    if page.confirm_revoke.as_deref() == Some(token.id.as_str()) {
        let confirm = Button::make(t("fly-api-tokens-revoke-confirm-action"))
            .color(Color::Danger)
            .size(Size::Sm)
            .action(ACTION_CONFIRM_REVOKE.to_owned())
            .arguments(vec![json!(token.id)]);
        let cancel = Button::make(t("fly-cancel"))
            .size(Size::Sm)
            .action(ACTION_CANCEL_REVOKE.to_owned());
        sink.buf
            .push_static("<div class=\"kxed-fly-pat-revoke-confirm\"><p>");
        sink.buf.push_escaped(&t("fly-api-tokens-revoke-confirm"));
        sink.buf
            .push_static("</p><div class=\"kxed-fly-pat-revoke-actions\">");
        ctx.render(confirm, sink);
        ctx.render(cancel, sink);
        sink.buf.push_static("</div></div>");
    } else {
        ctx.render(
            Button::make(t("fly-api-tokens-revoke"))
                .ghost()
                .color(Color::Danger)
                .size(Size::Sm)
                .action(ACTION_ASK_REVOKE.to_owned())
                .arguments(vec![json!(token.id)]),
            sink,
        );
    }
    sink.buf.push_static("</td></tr>");
}
