use super::PendingTotpDisplay;
use crate::livecell::fly::http::actions::qr;
use crate::livecell::fly::http::forms::FieldIssue;
use crate::livecell::fly::http::status;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::fly::account::{AccountError, AccountForm, AccountInput, AccountPage};
use kxed_livecell::sdui::Code;
use kxed_livecell::{
    elements::{HtmlButton, HtmlDetails, HtmlDiv, HtmlLi, HtmlP, HtmlSummary, HtmlUl, ToHtml},
    Html,
};

pub(super) fn enrollment_page(
    accounts: &FlyAccounts,
    words: &Words,
    display: Option<&PendingTotpDisplay>,
    issue: Option<FieldIssue>,
    error: Option<AccountError>,
) -> AccountPage {
    let mut page = status::page(words, "fly-account-totp-enable", error);
    if let Some(display) = display {
        let text = |key: &str| {
            HtmlP::new()
                .class("kxed-account-note")
                .child(Html::text(&words.t(key)))
                .to_html()
        };
        let codes = HtmlUl::new()
            .class("kxed-recovery-codes")
            .children(display.recovery_codes.iter().map(|code| {
                HtmlLi::new()
                    .class("kxed-recovery-code")
                    .child(Html::text(code))
                    .to_html()
            }))
            .to_html();
        let secret_block = Code::block(display.secret.clone())
            .copyable()
            .copy_label(words.t_or("fly-totp-copy-secret", "复制密钥", "Copy secret"))
            .render();
        let uri_details = HtmlDetails::new()
            .class("kxed-totp-uri-details")
            .child(
                HtmlSummary::new()
                    .class("kxed-account-note")
                    .child(Html::text(&words.t_or(
                        "fly-totp-uri-details",
                        "查看 otpauth:// 配置链接",
                        "Show otpauth:// setup URI",
                    ))),
            )
            .child(
                Code::block(display.uri.clone())
                    .copyable()
                    .copy_label(words.t_or("sdui-copy", "复制", "Copy"))
                    .render(),
            )
            .to_html();
        page = page.child(text("fly-account-totp-instructions"));
        if let Some(svg) = qr::render_svg(&display.uri, &words.t("fly-account-totp-enable")) {
            page = page.child(HtmlDiv::new().class("kxed-totp-qr").child(svg).to_html());
        }
        page = page
            .child(secret_block)
            .child(uri_details)
            .child(text("fly-account-recovery-codes"))
            .child(codes);
        if !display.recovery_codes.is_empty() {
            let joined_codes = display.recovery_codes.join("\n");
            let copy_recovery = HtmlDiv::new()
                .class("kxed-actions")
                .child(
                    HtmlButton::new()
                        .r#type("button")
                        .class("kxed-button kxed-button-outlined")
                        .attr("data-kxed-size", "sm")
                        .data("livecell-copy", joined_codes)
                        .child(Html::text(&words.t_or(
                            "fly-totp-copy-recovery",
                            "复制全部恢复码",
                            "Copy all recovery codes",
                        ))),
                )
                .to_html();
            page = page.child(copy_recovery);
        }
    }
    page.form(confirmation_form(accounts, words, issue))
}

fn confirmation_form(
    accounts: &FlyAccounts,
    words: &Words,
    issue: Option<FieldIssue>,
) -> AccountForm {
    let input = AccountInput::text("code", words.t("fly-account-code"), "")
        .autocomplete("one-time-code")
        .inputmode("numeric")
        .required();
    let input = match issue {
        Some(issue) => input.error(words.t(issue.message)),
        None => input,
    };
    AccountForm::new(
        accounts.path("totp-confirm"),
        words.t("fly-account-totp-confirm"),
    )
    .primary()
    .as_main_form()
    .input(input)
}

#[cfg(test)]
mod tests {
    use super::{enrollment_page, PendingTotpDisplay};
    use crate::livecell::fly::http::words::Words;
    use crate::livecell::fly::FlyAccounts;
    use kxed_livecell::fly::account::{
        AccountError, AccountProfile, AccountService, AccountTenant,
    };
    use kxed_livecell::Viewer;
    use std::sync::Arc;

    struct DummyService;

    impl AccountService for DummyService {
        async fn is_session_valid(&self, _: &Viewer, _: &str) -> Result<bool, AccountError> {
            Ok(false)
        }
        async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, AccountError> {
            Ok(false)
        }
        async fn profile(&self, _: &Viewer) -> Result<AccountProfile, AccountError> {
            Err(AccountError::SignedOut)
        }
        async fn update_profile(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
            Ok(())
        }
        async fn tenants(&self, _: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
            Ok(Vec::new())
        }
        async fn select_tenant(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
            Ok(())
        }
    }

    #[test]
    fn totp_enrollment_renders_copyable_secret_folded_uri_and_copy_all_recovery_codes() {
        let accounts =
            FlyAccounts::new("/account", "/admin", Arc::new(DummyService)).expect("valid accounts");
        let display = PendingTotpDisplay {
            subject: "u-1".to_owned(),
            secret: "JBSWY3DPEHPK3PXP".to_owned(),
            uri: "otpauth://totp/Kxed:alice?secret=JBSWY3DPEHPK3PXP&issuer=Kxed".to_owned(),
            recovery_codes: vec!["AAAA-1111".to_owned(), "BBBB-2222".to_owned()],
        };

        let zh = Words::chinese();
        let zh_html = zh.render_account_page(
            enrollment_page(&accounts, &zh, Some(&display), None, None),
            "csrf-tok",
        );
        assert!(zh_html.contains("kxed-code-block"), "{zh_html}");
        assert!(
            zh_html.contains(r#"data-livecell-copy="JBSWY3DPEHPK3PXP""#),
            "{zh_html}"
        );
        assert!(
            zh_html.contains("<details class=\"kxed-totp-uri-details\">"),
            "{zh_html}"
        );
        assert!(
            zh_html.contains(
                r#"data-livecell-copy="otpauth://totp/Kxed:alice?secret=JBSWY3DPEHPK3PXP&amp;issuer=Kxed""#
            ),
            "{zh_html}"
        );
        assert!(
            zh_html.contains("data-livecell-copy=\"AAAA-1111\nBBBB-2222\""),
            "{zh_html}"
        );
        assert!(zh_html.contains("复制全部恢复码"), "{zh_html}");

        let en = Words::english();
        let en_html = en.render_account_page(
            enrollment_page(&accounts, &en, Some(&display), None, None),
            "csrf-tok",
        );
        assert!(en_html.contains("Copy secret"), "{en_html}");
        assert!(en_html.contains("Copy all recovery codes"), "{en_html}");
    }
}
