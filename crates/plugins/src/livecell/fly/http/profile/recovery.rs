use crate::livecell::fly::http::forms::FieldIssue;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::http::{session as fly_session, Failure};
use crate::livecell::fly::FlyAccounts;
use crate::session::Session;
use kxed_livecell::elements::{
    HtmlButton, HtmlDiv, HtmlH2, HtmlLi, HtmlP, HtmlSection, HtmlUl, ToHtml,
};
use kxed_livecell::fly::account::{AccountForm, AccountInput};
use kxed_livecell::{Html as Content, Viewer};
use serde::{Deserialize, Serialize};

/// 绑定 TOTP 确认或重新生成恢复码后写入当前会话的一次性明文恢复码槽，读取一次即销毁。
#[derive(Clone, Serialize, Deserialize)]
pub(in crate::livecell::fly::http) struct RecoveryCodesFlash {
    pub subject: String,
    pub codes: Vec<String>,
}

pub(in crate::livecell::fly::http) async fn store_recovery_codes_flash(
    session: &Session,
    subject: &str,
    codes: Vec<String>,
) -> Result<(), Failure> {
    if codes.is_empty() {
        return Ok(());
    }
    session
        .insert(
            fly_session::RECOVERY_CODES_FLASH_KEY,
            RecoveryCodesFlash {
                subject: subject.to_owned(),
                codes,
            },
        )
        .await?;
    Ok(())
}

pub(super) async fn take_recovery_codes_flash(
    session: &Session,
    viewer: &Viewer,
) -> Result<Option<Vec<String>>, Failure> {
    let Some(flash) = session
        .remove::<RecoveryCodesFlash>(fly_session::RECOVERY_CODES_FLASH_KEY)
        .await?
    else {
        return Ok(None);
    };
    session.save().await?;
    let matches_viewer = viewer.subject() == Some(flash.subject.as_str());
    Ok((matches_viewer && !flash.codes.is_empty()).then_some(flash.codes))
}

pub(super) fn render_recovery_codes_card(
    words: &Words,
    heading: &str,
    codes: &[String],
) -> Content {
    let list = HtmlUl::new()
        .class("kxed-recovery-codes")
        .children(codes.iter().map(|code| {
            HtmlLi::new()
                .class("kxed-recovery-code")
                .child(Content::text(code))
                .to_html()
        }))
        .to_html();
    let copy_action = HtmlDiv::new()
        .class("kxed-actions")
        .child(
            HtmlButton::new()
                .r#type("button")
                .class("kxed-button kxed-button-outlined")
                .attr("data-kxed-size", "sm")
                .data("livecell-copy", codes.join("\n"))
                .child(Content::text(&words.t("fly-totp-copy-recovery"))),
        )
        .to_html();
    HtmlSection::new()
        .class("kxed-account-group")
        .attr("data-kxed-recovery-codes-once", "true")
        .child(
            HtmlH2::new()
                .class("kxed-account-group-title")
                .child(Content::text(heading)),
        )
        .child(HtmlP::new().class("kxed-account-note").child(Content::text(
            &words.t("fly-account-recovery-codes-once-hint"),
        )))
        .child(list)
        .child(copy_action)
        .to_html()
}

pub(super) fn regenerate_form(
    accounts: &FlyAccounts,
    words: &Words,
    issue: Option<FieldIssue>,
) -> AccountForm {
    let input = AccountInput::text("code", words.t("fly-account-code"), "")
        .autocomplete("one-time-code")
        .inputmode("numeric")
        .helper(words.t("fly-account-recovery-codes-regenerate-hint"))
        .required();
    let input = match issue {
        Some(issue) if issue.form == "totp-recovery-codes" && issue.field == "code" => {
            input.error(words.t(issue.message))
        }
        _ => input,
    };
    AccountForm::new(
        accounts.path("totp/recovery-codes"),
        words.t("fly-account-recovery-codes-regenerate"),
    )
    .heading(words.t("fly-account-recovery-codes-regenerate-heading"))
    .input(input)
}
