mod issue;
mod list;
#[cfg(test)]
mod tests;

use super::IssuedApiToken;
use super::page::{ACTION_DISMISS_TOKEN, ApiTokensPage};
use crate::sdui::{Alert, Button, Code, RenderCtx, SchemaRender, Size};
use kxed_view::{View, view};

pub(super) fn page<'a>(page: &'a ApiTokensPage, ctx: RenderCtx<'a>) -> impl View + 'a {
    let t = |key: &str| crate::fly::i18n::text(&ctx, key, &[]);
    let paused_reason = page.token_issuance_paused_reason();
    let subheading_key = if paused_reason.is_some() {
        "fly-api-tokens-subheading-paused"
    } else {
        "fly-api-tokens-subheading"
    };
    let heading = t("fly-api-tokens-title");
    let subheading = t(subheading_key);
    let paused = paused_reason.map(|reason| {
        let description = if reason.trim().is_empty() {
            t("fly-api-tokens-issuance-paused")
        } else {
            reason.trim().to_owned()
        };
        ctx.render(Alert::warning(t("fly-api-tokens-paused-title")).description(description))
    });
    let impersonating = page
        .impersonating
        .then(|| ctx.render(Alert::warning(t("fly-api-tokens-impersonation-forbidden"))));
    let error = page
        .form_error
        .map(|error| ctx.render(Alert::error(t(error.message_key()))));
    view! {
        <div class="kxed-fly-pat">
            <div class="kxed-fly-pat-header">
                <h1 class="kxed-fly-pat-heading">{&heading}</h1>
                <p class="kxed-fly-pat-subheading">{&subheading}</p>
            </div>
            {(
                &paused,
                &impersonating,
                page.newly_issued.as_ref().map(|issued| reveal_card(&ctx, issued)),
                &error,
                paused_reason.is_none().then(|| issue::issue_card(page, &ctx)),
                list::list_card(page, &ctx),
            )}
        </div>
    }
}

fn reveal_card<'a>(ctx: &'a RenderCtx<'a>, issued: &IssuedApiToken) -> impl View + 'a {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let warning = ctx.render(
        Alert::warning(t("fly-api-tokens-reveal-title"))
            .description(t("fly-api-tokens-reveal-warning")),
    );
    let code = ctx.render(
        Code::block(issued.plain_token.clone())
            .copyable()
            .copy_label(t("fly-api-tokens-copy")),
    );
    let dismiss = ctx.render(
        Button::make(t("fly-api-tokens-dismiss"))
            .variant_default()
            .size(Size::Xs)
            .action(ACTION_DISMISS_TOKEN.to_owned()),
    );
    view! {
        <section class="kxed-fly-pat-reveal" role="status">
            {(&warning, &code)}
            <div class="kxed-fly-pat-reveal-actions">
                {&dismiss}
            </div>
        </section>
    }
}
