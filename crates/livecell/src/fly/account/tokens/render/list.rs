use super::super::page::{
    ApiTokensPage, ACTION_ASK_REVOKE, ACTION_CANCEL_REVOKE, ACTION_CONFIRM_REVOKE, ACTION_RETRY,
};
use super::super::ApiTokenSummary;
use crate::sdui::{
    render_timestamp, Alert, Badge, Button, Color, EmptyState, RenderCtx, RenderSink, RenderSsr,
    SchemaRender, Size,
};
use kxed_view::{view, Lazy};
use serde_json::json;

pub(super) fn list_card(page: &ApiTokensPage, ctx: &RenderCtx<'_>, sink: &mut RenderSink<'_>) {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let heading = t("fly-api-tokens-list-heading");
    sink.render(view! {
        <section class="kxed-fly-pat-card">
            <h2>{&heading}</h2>
            @if let Some(error) = page.load_error {
                <div class="kxed-fly-pat-revoke-confirm">
                    {Lazy::new(|s: &mut RenderSink<'_>| {
                        ctx.render(Alert::error(t(error.message_key())), s);
                        ctx.render(
                            Button::make(t("fly-try-again")).action(ACTION_RETRY.to_owned()),
                            s,
                        );
                    })}
                </div>
            } else if page.tokens.is_empty() {
                {Lazy::new(|s: &mut RenderSink<'_>| {
                    ctx.render(
                        EmptyState::make()
                            .title(t("fly-api-tokens-empty"))
                            .description(t("fly-api-tokens-empty-description")),
                        s,
                    );
                })}
            } else {
                {Lazy::new(|s: &mut RenderSink<'_>| token_table(page, ctx, s))}
            }
        </section>
    });
}

fn token_table(page: &ApiTokensPage, ctx: &RenderCtx<'_>, sink: &mut RenderSink<'_>) {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let headers = [
        "fly-api-tokens-name",
        "fly-api-tokens-abilities",
        "fly-api-tokens-created-at",
        "fly-api-tokens-last-used-at",
        "fly-api-tokens-expires-at",
        "fly-api-tokens-actions",
    ];
    sink.render(view! {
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
                        {Lazy::new(|s: &mut RenderSink<'_>| token_row(page, ctx, token, s))}
                    }
                </tbody>
            </table>
        </div>
    });
}

fn token_row(
    page: &ApiTokensPage,
    ctx: &RenderCtx<'_>,
    token: &ApiTokenSummary,
    sink: &mut RenderSink<'_>,
) {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let confirming = page.confirm_revoke.as_deref() == Some(token.id.as_str());
    sink.render(view! {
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
                                (label, Color::Default)
                            };
                            ctx.render(Badge::make(label).color(color), s);
                        }
                    })}
                </div>
            </td>
            <td>{Lazy::new(|s: &mut RenderSink<'_>| render_timestamp(token.created_at).render_to(s))}</td>
            <td>
                @match token.last_used_at {
                    Some(ts) => {
                        {Lazy::new(|s: &mut RenderSink<'_>| render_timestamp(ts).render_to(s))}
                    },
                    None => {
                        <span>{t("fly-api-tokens-never-used")}</span>
                    },
                }
            </td>
            <td>{Lazy::new(|s: &mut RenderSink<'_>| render_timestamp(token.expires_at).render_to(s))}</td>
            <td>
                @if confirming {
                    <div class="kxed-fly-pat-revoke-confirm">
                        <p>{t("fly-api-tokens-revoke-confirm")}</p>
                        <div class="kxed-fly-pat-revoke-actions">
                            {Lazy::new(|s: &mut RenderSink<'_>| {
                                ctx.render(
                                    Button::make(t("fly-api-tokens-revoke-confirm-action"))
                                        .color(Color::Danger)
                                        .size(Size::Sm)
                                        .action(ACTION_CONFIRM_REVOKE.to_owned())
                                        .arguments(vec![json!(token.id)]),
                                    s,
                                );
                                ctx.render(
                                    Button::make(t("fly-cancel"))
                                        .size(Size::Sm)
                                        .action(ACTION_CANCEL_REVOKE.to_owned()),
                                    s,
                                );
                            })}
                        </div>
                    </div>
                } else {
                    {Lazy::new(|s: &mut RenderSink<'_>| {
                        ctx.render(
                            Button::make(t("fly-api-tokens-revoke"))
                                .ghost()
                                .color(Color::Danger)
                                .size(Size::Sm)
                                .action(ACTION_ASK_REVOKE.to_owned())
                                .arguments(vec![json!(token.id)]),
                            s,
                        );
                    })}
                }
            </td>
        </tr>
    });
}
