use super::super::ApiTokenSummary;
use super::super::page::{
    ACTION_ASK_REVOKE, ACTION_CANCEL_REVOKE, ACTION_CONFIRM_REVOKE, ACTION_RETRY, ApiTokensPage,
};
use crate::sdui::{
    Alert, Badge, Button, Color, EmptyState, RenderCtx, RenderSink, SchemaRender, Size,
    render_timestamp,
};
use kxed_view::{Lazy, View, view};
use serde_json::json;

pub(super) fn list_card<'a>(page: &'a ApiTokensPage, ctx: &'a RenderCtx<'a>) -> impl View + 'a {
    let t = move |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let heading = t("fly-api-tokens-list-heading");
    view! {
        <section class="kxed-fly-pat-card">
            <h2>{&heading}</h2>
            @if let Some(error) = page.load_error {
                <div class="kxed-fly-pat-revoke-confirm">
                    {(
                        ctx.render(Alert::error(t(error.message_key()))),
                        ctx.render(Button::make(t("fly-try-again")).variant_default().action(ACTION_RETRY.to_owned())),
                    )}
                </div>
            } else if page.tokens.is_empty() {
                {ctx.render(EmptyState::make()
                    .title(t("fly-api-tokens-empty"))
                    .description(t("fly-api-tokens-empty-description")))}
            } else {
                {token_table(page, ctx)}
            }
        </section>
    }
}

fn token_table<'a>(page: &'a ApiTokensPage, ctx: &'a RenderCtx<'a>) -> impl View + 'a {
    let t = move |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let headers = [
        "fly-api-tokens-name",
        "fly-api-tokens-abilities",
        "fly-api-tokens-created-at",
        "fly-api-tokens-last-used-at",
        "fly-api-tokens-expires-at",
        "fly-api-tokens-actions",
    ];
    view! {
        <div class="kxed-fly-pat-table-wrap" tabindex="0">
            <table class="kxed-fly-pat-table">
                <thead>
                    <tr>
                        @for key in headers key=key {
                            <th>{t(key)}</th>
                        }
                    </tr>
                </thead>
                <tbody>
                    @for token in &page.tokens key=&token.id {
                        {token_row(page, ctx, token)}
                    }
                </tbody>
            </table>
        </div>
    }
}

fn token_row<'a>(
    page: &'a ApiTokensPage,
    ctx: &'a RenderCtx<'a>,
    token: &'a ApiTokenSummary,
) -> impl View + 'a {
    let t = move |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let confirming = page.confirm_revoke.as_deref() == Some(token.id.as_str());
    view! {
        <tr>
            <td>{&token.name}</td>
            <td>
                <div class="kxed-fly-pat-badges">
                    {Lazy::new(|s: &mut RenderSink<'_>| {
                        for code in &token.abilities {
                            let (label, color) = if code == "*" {
                                (t("fly-api-tokens-full-access"), Color::Primary)
                            } else {
                                let label = page
                                    .abilities
                                    .iter()
                                    .find(|item| item.code == *code)
                                    .map_or_else(|| code.clone(), |item| item.label.clone());
                                (label, Color::Gray)
                            };
                            s.render(ctx.render(Badge::make(label).color(color)));
                        }
                    })}
                </div>
            </td>
            <td>{render_timestamp(token.created_at)}</td>
            <td>
                @match token.last_used_at {
                    Some(ts) => {
                        {render_timestamp(ts)}
                    },
                    None => {
                        <span>{t("fly-api-tokens-never-used")}</span>
                    },
                }
            </td>
            <td>{render_timestamp(token.expires_at)}</td>
            <td>
                @if confirming {
                    <div class="kxed-fly-pat-revoke-confirm">
                        <p>{t("fly-api-tokens-revoke-confirm")}</p>
                        <div class="kxed-fly-pat-revoke-actions">
                            {(
                                ctx.render(Button::make(t("fly-api-tokens-revoke-confirm-action"))
                                    .color(Color::Danger)
                                    .size(Size::Xs)
                                    .action(ACTION_CONFIRM_REVOKE.to_owned())
                                    .arguments(vec![json!(token.id)])),
                                ctx.render(Button::make(t("fly-cancel"))
                                    .variant_default()
                                    .size(Size::Xs)
                                    .action(ACTION_CANCEL_REVOKE.to_owned())),
                            )}
                        </div>
                    </div>
                } else {
                    {ctx.render(Button::make(t("fly-api-tokens-revoke"))
                        .subtle()
                        .color(Color::Danger)
                        .size(Size::Xs)
                        .extra_attribute("aria-label", crate::fly::i18n::text(ctx, "fly-api-tokens-revoke-item", &[("item", token.name.as_str().into())]))
                        .action(ACTION_ASK_REVOKE.to_owned())
                        .arguments(vec![json!(token.id)]))}
                }
            </td>
        </tr>
    }
}
