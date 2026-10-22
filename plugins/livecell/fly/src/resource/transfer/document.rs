//! 导入页、导入结果与失败结果页：与账户页同一个单任务外观（`AccountPage` 加后台主题），不带 Panel 导航；
//! 出口都回到列表。导入表单是原生 multipart 提交，不经 Livecell 连接。

use super::TransferFailure;
use crate::i18n;
use crate::resource::{ResourceError, ResourceErrorKind};
use kxed_livecell_sdui::account::AccountPage;
use kxed_livecell_sdui::elements::{
    HtmlButton, HtmlDiv, HtmlForm, HtmlInput, HtmlLabel, HtmlLi, HtmlP, HtmlUl, ToHtml,
};
use kxed_livecell_sdui::{
    AssetSource, Color, Html, Language, Link, ResultStatus, ResultView, Schema, Style,
};

/// 一个出口：主操作在前，其余是 default 按钮。
pub(crate) struct Exit {
    pub label: String,
    pub href: String,
}

impl Exit {
    pub(super) fn to_list(language: &Language, list: String) -> Self {
        Self {
            label: i18n::text(language, "fly-transfer-back", &[]),
            href: list,
        }
    }
}

pub(super) fn page(language: &Language, title: &str, blocks: Vec<Html>) -> String {
    let feedback = ResultView::make(ResultStatus::Info).render();
    let mut page = AccountPage::new(title)
        .lang(language.locale().to_string())
        .class("kxed-fly")
        .style(crate::ADMIN_STYLE);
    if let Some(content) = feedback.assets().file("feedback.css") {
        page = page.style(Style {
            source: AssetSource::File {
                logical_path: "assets/feedback.css",
                content,
            },
        });
    }
    blocks
        .into_iter()
        .fold(page, AccountPage::child)
        .document("")
}

pub(super) fn result(
    status: ResultStatus,
    title: String,
    detail: Option<String>,
    exits: &[Exit],
) -> Html {
    let actions = exits
        .iter()
        .enumerate()
        .fold(Schema::new(), |actions, (index, exit)| {
            let link = Link::make(exit.label.clone(), exit.href.clone()).button();
            actions.component(match index {
                0 => link.color(Color::Primary),
                _ => link,
            })
        });
    let mut view = ResultView::make(status).title(title).extra(actions);
    if let Some(detail) = detail {
        view = view.subtitle(detail);
    }
    view.render()
}

pub(super) fn bullet_list(items: impl IntoIterator<Item = String>) -> Html {
    HtmlUl::new()
        .class("kxed-account-note")
        .children(
            items
                .into_iter()
                .map(|item| HtmlLi::new().child(Html::text(&item)).to_html()),
        )
        .to_html()
}

/// 原生 multipart 表单：`csrf` 排在文件之前，host 读到文件前就能核对它；`accept` 只是浏览器提示，类型与大小由服务端判定。
pub(super) fn upload_form(
    language: &Language,
    csrf: &str,
    action: &str,
    note: &str,
    cancel: &str,
) -> Html {
    let t = |key: &str| i18n::text(language, key, &[]);
    let token = HtmlInput::new()
        .attr("type", "hidden")
        .attr("name", "csrf")
        .attr("value", csrf);
    let input = HtmlInput::new()
        .class("kxed-input")
        .attr("type", "file")
        .attr("name", "file")
        .attr("id", "kxed-import-file")
        .attr("accept", ".csv,text/csv")
        .attr("required", "")
        .attr("aria-required", "true");
    let field = HtmlDiv::new()
        .class("kxed-field")
        .child(
            HtmlLabel::new()
                .attr("for", "kxed-import-file")
                .class("kxed-label")
                .child(Html::text(&t("fly-import-file"))),
        )
        .child(HtmlDiv::new().class("kxed-input-wrap").child(input));
    let submit = HtmlButton::new()
        .attr("type", "submit")
        .class("kxed-button kxed-color-primary")
        .child(Html::text(&t("fly-import-submit")));
    let cancel = Link::make(t("fly-cancel"), cancel.to_string())
        .button()
        .render();
    HtmlForm::new()
        .attr("method", "post")
        .attr("enctype", "multipart/form-data")
        .attr("action", action)
        .attr("aria-label", t("fly-import-submit"))
        .class("kxed-account-form")
        .child(token)
        .child(
            HtmlP::new()
                .class("kxed-account-note")
                .child(Html::text(note)),
        )
        .child(field)
        .child(
            HtmlDiv::new()
                .class("kxed-account-actions")
                .child(submit)
                .child(cancel),
        )
        .to_html()
}

/// 失败按种类给状态码与结果页：无权 403、找不到 404、输入问题 422、冲突 409、可重试 503，其余 500。
pub(crate) fn failure(
    language: &Language,
    error: &ResourceError,
    exit: Option<Exit>,
) -> TransferFailure {
    let (status, view) = match error.kind() {
        ResourceErrorKind::Denied => (403, ResultStatus::Forbidden),
        ResourceErrorKind::NotFound => (404, ResultStatus::NotFound),
        ResourceErrorKind::Invalid => (422, ResultStatus::Warning),
        ResourceErrorKind::Conflict => (409, ResultStatus::Warning),
        ResourceErrorKind::Failed => (503, ResultStatus::ServerError),
        _ => (500, ResultStatus::ServerError),
    };
    let exits: Vec<Exit> = exit.into_iter().collect();
    let title = i18n::text(language, "fly-transfer-failed", &[]);
    let block = result(view, error.localized_message(language), None, &exits);
    TransferFailure {
        status,
        document: page(language, &title, vec![block]),
    }
}
