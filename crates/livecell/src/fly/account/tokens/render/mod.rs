mod issue;
mod list;
#[cfg(test)]
mod tests;

use super::page::{ApiTokensPage, ACTION_DISMISS_TOKEN};
use super::IssuedApiToken;
use crate::sdui::{Alert, Button, Code, RenderCtx, RenderSink, SchemaRender, Size};
use kxed_view::{view, Lazy};

pub(super) fn page(page: &ApiTokensPage, ctx: &RenderCtx<'_>, sink: &mut RenderSink<'_>) {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let paused_reason = page.token_issuance_paused_reason();
    let subheading_key = if paused_reason.is_some() {
        "fly-api-tokens-subheading-paused"
    } else {
        "fly-api-tokens-subheading"
    };
    let heading = t("fly-api-tokens-title");
    let subheading = t(subheading_key);
    sink.render(view! {
        <div class="kxed-fly-pat">
            <div class="kxed-fly-pat-header">
                <h1 class="kxed-fly-pat-heading">{&heading}</h1>
                <p class="kxed-fly-pat-subheading">{&subheading}</p>
            </div>
            {Lazy::new(|s: &mut RenderSink<'_>| {
                if let Some(raw_reason) = paused_reason {
                    let description = if raw_reason.trim().is_empty() {
                        t("fly-api-tokens-issuance-paused")
                    } else {
                        raw_reason.trim().to_owned()
                    };
                    ctx.render(
                        Alert::warning(t("fly-api-tokens-paused-title")).description(description),
                        s,
                    );
                }
                if page.impersonating {
                    ctx.render(
                        Alert::warning(t("fly-api-tokens-impersonation-forbidden")),
                        s,
                    );
                }
                if let Some(issued) = &page.newly_issued {
                    reveal_card(ctx, issued, s);
                }
                if let Some(error) = page.form_error {
                    ctx.render(Alert::error(t(error.message_key())), s);
                }
                if paused_reason.is_none() {
                    issue::issue_card(page, ctx, s);
                }
                list::list_card(page, ctx, s);
            })}
        </div>
    });
}

fn reveal_card(ctx: &RenderCtx<'_>, issued: &IssuedApiToken, sink: &mut RenderSink<'_>) {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    sink.render(view! {
        <section class="kxed-fly-pat-reveal" role="status">
            {Lazy::new(|s: &mut RenderSink<'_>| {
                ctx.render(
                    Alert::warning(t("fly-api-tokens-reveal-title"))
                        .description(t("fly-api-tokens-reveal-warning")),
                    s,
                );
                ctx.render(
                    Code::block(issued.plain_token.clone())
                        .copyable()
                        .copy_label(t("fly-api-tokens-copy")),
                    s,
                );
            })}
            <div class="kxed-fly-pat-reveal-actions">
                {Lazy::new(|s: &mut RenderSink<'_>| {
                    ctx.render(
                        Button::make(t("fly-api-tokens-dismiss"))
                            .size(Size::Sm)
                            .action(ACTION_DISMISS_TOKEN.to_owned()),
                        s,
                    );
                })}
            </div>
        </section>
    });
}
