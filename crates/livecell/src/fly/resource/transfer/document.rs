//! 导入页、导入结果与失败结果页。挂在 Panel 里时带 Panel 外壳（侧栏、顶栏与面包屑）；Panel 准入之前的拒绝与导出失败用账户页的单任务外观（`AccountPage` 加后台主题）。
//! 出口都回到列表；导入表单是原生 multipart 提交，不经 Livecell 连接。

use super::TransferFailure;
use crate::fly::i18n;
use crate::fly::panel::PanelFrame;
use crate::fly::resource::{ResourceError, ResourceErrorKind};
use crate::sdui::account::AccountPage;
use crate::sdui::elements::{
    HtmlBody, HtmlButton, HtmlDiv, HtmlForm, HtmlHead, HtmlHtml, HtmlInput, HtmlLabel, HtmlLi,
    HtmlMeta, HtmlP, HtmlStyle, HtmlTitle, HtmlUl, ToHtml,
};
use crate::sdui::{
    AssetDescriptor, AssetDescriptorSource, AssetSource, Assets, Color, HeadTag, Html, Language,
    Link, ResultStatus, ResultView, Schema, Style,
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

pub(super) fn page(
    language: &Language,
    title: &str,
    frame: Option<&PanelFrame>,
    head: &[HeadTag],
    blocks: Vec<Html>,
) -> String {
    match frame {
        Some(frame) => framed(language, title, frame, blocks),
        None => single(language, title, head, blocks),
    }
}

/// Panel 外壳里的页面：没有 Livecell 页面连接。基础样式与脚本按 host 交来的 Layout head 元素同源外链，与 Panel 页一样跟随本地覆盖；
/// 组件样式内联。主题脚本先于 runtime 与 Alpine，外壳的账户菜单、侧栏与配色切换才能工作。
fn framed(language: &Language, title: &str, frame: &PanelFrame, blocks: Vec<Html>) -> String {
    let content = HtmlDiv::new()
        .class("kxed-fly-transfer")
        .children(blocks)
        .to_html();
    let shell = frame.render(language, title, content);
    let assets = shell.assets().clone().styles([crate::fly::ADMIN_STYLE]);
    let mut head = HtmlHead::new()
        .child(HtmlMeta::new().charset("utf-8"))
        .child(
            HtmlMeta::new()
                .name("viewport")
                .content("width=device-width,initial-scale=1"),
        )
        .child(HtmlTitle::new().child(Html::text(title)));
    let layout = |wanted: fn(&HeadTag) -> bool| {
        frame
            .head()
            .iter()
            .filter(move |tag| wanted(tag))
            .filter_map(|tag| tag.to_html().ok())
            .map(Html::dangerously_from_raw)
    };
    head = head.children(layout(|tag| {
        matches!(tag, HeadTag::Link(_) | HeadTag::Style { .. })
    }));
    for css in inline_styles(&assets) {
        head = head.child(HtmlStyle::new().child(Html::dangerously_from_raw(css)));
    }
    head = head.children(layout(|tag| matches!(tag, HeadTag::Script { .. })));
    let html = HtmlHtml::new()
        .attr("lang", language.locale().to_string())
        .child(head)
        .child(HtmlBody::new().attr("style", "margin:0").child(shell))
        .to_html();
    format!("<!doctype html>{}", html.into_string())
}

/// 外壳与内容各组件声明的样式文件按声明顺序取出正文；远程样式不内联。
fn inline_styles(assets: &Assets) -> Vec<&'static str> {
    assets
        .descriptors()
        .into_iter()
        .filter_map(|descriptor| match descriptor {
            AssetDescriptor::Style {
                source: AssetDescriptorSource::File { url },
                ..
            } => assets.file(url.strip_prefix("assets/")?),
            _ => None,
        })
        .collect()
}

fn single(language: &Language, title: &str, head: &[HeadTag], blocks: Vec<Html>) -> String {
    let feedback = ResultView::make(ResultStatus::Info).render();
    let mut page = AccountPage::new(title)
        .lang(language.locale().to_string())
        .class("kxed-fly")
        .style(crate::fly::ADMIN_STYLE);
    if let Some(theme) = head.iter().find(|tag| tag.is_theme_script()) {
        page = page.head(theme.clone());
    }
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
    accept: &str,
    template_links: &[Exit],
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
        .attr("accept", accept)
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
    let mut actions = HtmlDiv::new()
        .class("kxed-account-actions")
        .child(submit)
        .child(cancel);
    for link in template_links {
        actions = actions.child(
            Link::make(link.label.clone(), link.href.clone())
                .button()
                .render(),
        );
    }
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
        .child(actions)
        .to_html()
}

/// 失败行错误回执下载表单：通过 session CSRF 保护，按已注册格式实时编码回传。
pub(super) fn error_receipt_form(
    csrf: &str,
    action: &str,
    payload: &str,
    formats: &[(&'static str, &'static str)],
) -> Html {
    let token = HtmlInput::new()
        .attr("type", "hidden")
        .attr("name", "csrf")
        .attr("value", csrf);
    let data = HtmlInput::new()
        .attr("type", "hidden")
        .attr("name", "receipt")
        .attr("value", payload);
    let mut buttons = HtmlDiv::new().class("kxed-account-actions");
    for (id, label) in formats {
        buttons = buttons.child(
            HtmlButton::new()
                .attr("type", "submit")
                .attr("name", "format")
                .attr("value", *id)
                .class("kxed-button")
                .child(Html::text(&format!("Download failed rows ({label})"))),
        );
    }
    HtmlForm::new()
        .attr("method", "post")
        .attr("action", action)
        .class("kxed-account-form")
        .child(token)
        .child(data)
        .child(buttons)
        .to_html()
}

/// 失败按种类给状态码与结果页：无权 403、找不到 404、输入问题 422、冲突 409、可重试 503，其余 500。
pub(crate) fn failure(
    language: &Language,
    error: &ResourceError,
    exit: Option<Exit>,
    frame: Option<&PanelFrame>,
    head: &[HeadTag],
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
        document: page(language, &title, frame, head, vec![block]),
    }
}
