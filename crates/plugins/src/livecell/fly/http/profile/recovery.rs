use crate::livecell::fly::http::forms::FieldIssue;
use crate::livecell::fly::http::status::RenderedFragment;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::http::{session as fly_session, Failure};
use crate::livecell::fly::FlyAccounts;
use crate::session::Session;
use kxed_livecell::fly::account::{AccountForm, AccountInput};
use kxed_livecell::Viewer;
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
) -> RenderedFragment {
    let hint = words.t("fly-account-recovery-codes-once-hint");
    let joined = codes.join("\n");
    let copy_label = words.t("fly-totp-copy-recovery");
    RenderedFragment::render(|sink| {
        sink.buf.push_static(
            "<section class=\"kxed-account-group\" data-kxed-recovery-codes-once=\"true\"><h2 class=\"kxed-account-group-title\">",
        );
        sink.buf.push_escaped(heading);
        sink.buf
            .push_static("</h2><p class=\"kxed-account-note\">");
        sink.buf.push_escaped(&hint);
        sink.buf
            .push_static("</p><ul class=\"kxed-recovery-codes\">");
        for code in codes {
            sink.buf.push_static("<li class=\"kxed-recovery-code\">");
            sink.buf.push_escaped(code);
            sink.buf.push_static("</li>");
        }
        sink.buf.push_static(
            "</ul><div class=\"kxed-actions\"><button type=\"button\" class=\"kxed-button kxed-button-outlined\" data-kxed-size=\"sm\" data-livecell-copy=\"",
        );
        sink.buf.push_attr_escaped(&joined);
        sink.buf.push_static("\">");
        sink.buf.push_escaped(&copy_label);
        sink.buf.push_static("</button></div></section>");
    })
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
