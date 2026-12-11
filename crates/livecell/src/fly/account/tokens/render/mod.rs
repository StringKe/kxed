mod issue;
mod list;
#[cfg(test)]
mod tests;

use super::page::{ApiTokensPage, ACTION_DISMISS_TOKEN};
use super::IssuedApiToken;
use crate::sdui::elements::{HtmlDiv, HtmlH1, HtmlP, HtmlSection, ToHtml};
use crate::sdui::{Alert, Button, Code, Html, RenderCtx, SchemaRender, Size};

pub(super) fn page(page: &ApiTokensPage, ctx: &RenderCtx<'_>) -> Html {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let paused_reason = page.token_issuance_paused_reason();
    let subheading_key = if paused_reason.is_some() {
        "fly-api-tokens-subheading-paused"
    } else {
        "fly-api-tokens-subheading"
    };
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
                    .child(Html::text(&t(subheading_key))),
            ),
    );
    if let Some(raw_reason) = paused_reason {
        let description = if raw_reason.trim().is_empty() {
            t("fly-api-tokens-issuance-paused")
        } else {
            raw_reason.trim().to_owned()
        };
        root = root.child(
            ctx.render(Alert::warning(t("fly-api-tokens-paused-title")).description(description)),
        );
    }
    if page.impersonating {
        root = root.child(ctx.render(Alert::warning(t("fly-api-tokens-impersonation-forbidden"))));
    }
    if let Some(issued) = &page.newly_issued {
        root = root.child(reveal_card(ctx, issued));
    }
    if let Some(error) = page.form_error {
        root = root.child(ctx.render(Alert::error(t(error.message_key()))));
    }
    if paused_reason.is_none() {
        root = root.child(issue::issue_card(page, ctx));
    }
    root = root.child(list::list_card(page, ctx));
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
