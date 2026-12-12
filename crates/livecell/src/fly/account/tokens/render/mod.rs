mod issue;
mod list;
#[cfg(test)]
mod tests;

use super::page::{ApiTokensPage, ACTION_DISMISS_TOKEN};
use super::IssuedApiToken;
use crate::sdui::{Alert, Button, Code, RenderCtx, RenderSink, SchemaRender, Size};

pub(super) fn page(page: &ApiTokensPage, ctx: &RenderCtx<'_>, sink: &mut RenderSink<'_>) {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let paused_reason = page.token_issuance_paused_reason();
    let subheading_key = if paused_reason.is_some() {
        "fly-api-tokens-subheading-paused"
    } else {
        "fly-api-tokens-subheading"
    };
    sink.buf
        .push_static("<div class=\"kxed-fly-pat\"><div class=\"kxed-fly-pat-header\"><h1 class=\"kxed-fly-pat-heading\">");
    sink.buf.push_escaped(&t("fly-api-tokens-title"));
    sink.buf
        .push_static("</h1><p class=\"kxed-fly-pat-subheading\">");
    sink.buf.push_escaped(&t(subheading_key));
    sink.buf.push_static("</p></div>");
    if let Some(raw_reason) = paused_reason {
        let description = if raw_reason.trim().is_empty() {
            t("fly-api-tokens-issuance-paused")
        } else {
            raw_reason.trim().to_owned()
        };
        ctx.render(
            Alert::warning(t("fly-api-tokens-paused-title")).description(description),
            sink,
        );
    }
    if page.impersonating {
        ctx.render(
            Alert::warning(t("fly-api-tokens-impersonation-forbidden")),
            sink,
        );
    }
    if let Some(issued) = &page.newly_issued {
        reveal_card(ctx, issued, sink);
    }
    if let Some(error) = page.form_error {
        ctx.render(Alert::error(t(error.message_key())), sink);
    }
    if paused_reason.is_none() {
        issue::issue_card(page, ctx, sink);
    }
    list::list_card(page, ctx, sink);
    sink.buf.push_static("</div>");
}

fn reveal_card(ctx: &RenderCtx<'_>, issued: &IssuedApiToken, sink: &mut RenderSink<'_>) {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let warning = Alert::warning(t("fly-api-tokens-reveal-title"))
        .description(t("fly-api-tokens-reveal-warning"));
    let code = Code::block(issued.plain_token.clone())
        .copyable()
        .copy_label(t("fly-api-tokens-copy"));
    let dismiss = Button::make(t("fly-api-tokens-dismiss"))
        .size(Size::Sm)
        .action(ACTION_DISMISS_TOKEN.to_owned());
    sink.buf
        .push_static("<section class=\"kxed-fly-pat-reveal\" role=\"status\">");
    ctx.render(warning, sink);
    ctx.render(code, sink);
    sink.buf
        .push_static("<div class=\"kxed-fly-pat-reveal-actions\">");
    ctx.render(dismiss, sink);
    sink.buf.push_static("</div></section>");
}
