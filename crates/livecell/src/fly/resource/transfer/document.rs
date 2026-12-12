//! 导入页、导入结果与失败结果页。挂在 Panel 里时带 Panel 外壳（侧栏、顶栏与面包屑）；Panel 准入之前的拒绝与导出失败用账户页的单任务外观（`AccountPage` 加后台主题）。
//! 出口都回到列表；导入表单是原生 multipart 提交，不经 Livecell 连接。

use super::{Head, TransferFailure};
use crate::fly::i18n;
use crate::fly::panel::PanelFrame;
use crate::fly::resource::{ResourceError, ResourceErrorKind};
use crate::sdui::account::AccountPage;
use crate::sdui::{
    render_with_assets, Color, Language, Lazy, Link, RenderSink, RenderSsr, ResultStatus,
    ResultView, Schema,
};
use crate::{Layout, StaticDocumentOptions};

/// 预渲染的导入导出页面内容块（保留 HTML 与上浮资产）。
pub(super) struct RenderedBlock {
    html: String,
    assets: kxed_view::Assets,
}

impl RenderedBlock {
    fn from_sink(f: impl FnOnce(&mut RenderSink<'_>)) -> Self {
        let (html, assets) = render_with_assets(f);
        Self { html, assets }
    }

    #[cfg(test)]
    pub(super) fn text(value: &str) -> Self {
        Self::from_sink(|sink| sink.buf.push_escaped(value))
    }
}

impl RenderSsr for RenderedBlock {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        if !self.html.is_empty() {
            sink.buf.push_raw(&self.html);
        }
        sink.assets.extend_assets(&self.assets);
    }
}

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
    head: &Head,
    blocks: Vec<RenderedBlock>,
) -> String {
    match frame {
        Some(frame) => framed(language, title, frame, head, blocks),
        None => single(language, title, head, blocks),
    }
}

/// Panel 外壳里的页面：没有 Livecell 页面连接，全部经 `Layout::static_document` 输出，
/// 自动共享 `lang`/`dir`、`title_suffix`、`favicon`、`PageHead`、`STYLE_CSS` 与主题/runtime/Alpine 脚本。
fn framed(
    language: &Language,
    title: &str,
    frame: &PanelFrame,
    head: &Head,
    blocks: Vec<RenderedBlock>,
) -> String {
    let shell = frame.render(
        language,
        title,
        Lazy(|sink: &mut crate::RenderSink<'_>| {
            sink.buf.push_static("<div class=\"kxed-fly-transfer\">");
            for block in &blocks {
                block.render_to(sink);
            }
            sink.buf.push_static("</div>");
        }),
    );
    let extra_styles = [crate::fly::ADMIN_STYLE];
    let lang = language.locale().as_str();
    let dir = language.locale().direction().as_str();
    match &head.layout {
        Some(layout) => layout.static_document(
            StaticDocumentOptions::new(title)
                .with_lang(lang)
                .with_dir(dir)
                .with_body_style("margin:0")
                .with_scripts(true)
                .with_extra_styles(&extra_styles)
                .with_extra_head(frame.head()),
            shell,
        ),
        None => {
            let fallback = Layout::new();
            let extra = if frame.head().is_empty() {
                head.tags.as_ref()
            } else {
                frame.head()
            };
            let mut opts = StaticDocumentOptions::new(title)
                .with_lang(lang)
                .with_dir(dir)
                .with_body_style("margin:0")
                .with_scripts(extra.is_empty())
                .with_inline_core_styles(extra.is_empty())
                .with_extra_styles(&extra_styles)
                .with_extra_head(extra);
            opts.skip_layout_assets = !extra.is_empty();
            fallback.static_document(opts, shell)
        }
    }
}

fn single(language: &Language, title: &str, head: &Head, blocks: Vec<RenderedBlock>) -> String {
    let mut page = AccountPage::new(title)
        .lang(language.locale().to_string())
        .dir(language.locale().direction().as_str())
        .class("kxed-fly")
        .style(crate::fly::ADMIN_STYLE);
    for tag in head.tags.iter() {
        if tag.is_theme_script() || matches!(tag, crate::HeadTag::Meta(_) | crate::HeadTag::Link(_))
        {
            page = page.head(tag.clone());
        }
    }
    let page = blocks.into_iter().fold(page, AccountPage::child);
    match &head.layout {
        Some(layout) => page.document_with_layout(layout, ""),
        None => page.document(""),
    }
}

pub(super) fn result(
    status: ResultStatus,
    title: String,
    detail: Option<String>,
    exits: &[Exit],
) -> RenderedBlock {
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
    RenderedBlock::from_sink(|sink| view.render(sink))
}

pub(super) fn bullet_list(items: impl IntoIterator<Item = String>) -> RenderedBlock {
    RenderedBlock::from_sink(|sink| {
        sink.buf.push_static("<ul class=\"kxed-account-note\">");
        for item in items {
            sink.buf.push_static("<li>");
            sink.buf.push_escaped(&item);
            sink.buf.push_static("</li>");
        }
        sink.buf.push_static("</ul>");
    })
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
) -> RenderedBlock {
    let t = |key: &str| i18n::text(language, key, &[]);
    let submit_label = t("fly-import-submit");
    let file_label = t("fly-import-file");
    let cancel_label = t("fly-cancel");
    RenderedBlock::from_sink(|sink| {
        sink.buf
            .push_static("<form class=\"kxed-account-form\" method=\"post\" enctype=\"multipart/form-data\" action=\"");
        sink.buf.push_attr_escaped(action);
        sink.buf.push_static("\" aria-label=\"");
        sink.buf.push_attr_escaped(&submit_label);
        sink.buf.push_static("\">");

        sink.buf
            .push_static("<input name=\"csrf\" type=\"hidden\" value=\"");
        sink.buf.push_attr_escaped(csrf);
        sink.buf.push_static("\">");

        sink.buf.push_static("<p class=\"kxed-account-note\">");
        sink.buf.push_escaped(note);
        sink.buf.push_static("</p>");

        sink.buf.push_static("<div class=\"kxed-field\"><label class=\"kxed-label\" for=\"kxed-import-file\">");
        sink.buf.push_escaped(&file_label);
        sink.buf.push_static("</label><div class=\"kxed-input-wrap\"><input class=\"kxed-input\" type=\"file\" name=\"file\" id=\"kxed-import-file\" accept=\"");
        sink.buf.push_attr_escaped(accept);
        sink.buf
            .push_static("\" required=\"\" aria-required=\"true\"></div></div>");

        sink.buf.push_static("<div class=\"kxed-account-actions\"><button class=\"kxed-button kxed-color-primary\" type=\"submit\">");
        sink.buf.push_escaped(&submit_label);
        sink.buf.push_static("</button>");

        Link::make(cancel_label, cancel.to_string())
            .button()
            .render(sink);
        for link in template_links {
            Link::make(link.label.clone(), link.href.clone())
                .button()
                .render(sink);
        }

        sink.buf.push_static("</div></form>");
    })
}

/// 失败行错误回执下载表单：通过 session CSRF 保护，按已注册格式实时编码回传。
pub(super) fn error_receipt_form(
    csrf: &str,
    action: &str,
    payload: &str,
    formats: &[(&'static str, String)],
) -> RenderedBlock {
    RenderedBlock::from_sink(|sink| {
        sink.buf
            .push_static("<form class=\"kxed-account-form\" method=\"post\" action=\"");
        sink.buf.push_attr_escaped(action);
        sink.buf.push_static("\">");

        sink.buf
            .push_static("<input name=\"csrf\" type=\"hidden\" value=\"");
        sink.buf.push_attr_escaped(csrf);
        sink.buf.push_static("\">");

        sink.buf
            .push_static("<input type=\"hidden\" name=\"receipt\" value=\"");
        sink.buf.push_attr_escaped(payload);
        sink.buf.push_static("\">");

        sink.buf.push_static("<div class=\"kxed-account-actions\">");
        for (id, label) in formats {
            sink.buf
                .push_static("<button class=\"kxed-button\" type=\"submit\" name=\"format\" value=\"");
            sink.buf.push_attr_escaped(id);
            sink.buf.push_static("\">");
            sink.buf.push_escaped(label);
            sink.buf.push_static("</button>");
        }
        sink.buf.push_static("</div></form>");
    })
}

/// 失败按种类给状态码与结果页：无权 403、找不到 404、输入问题 422、冲突 409、可重试 503，其余 500。
pub(crate) fn failure(
    language: &Language,
    error: &ResourceError,
    exit: Option<Exit>,
    frame: Option<&PanelFrame>,
    head: &Head,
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
