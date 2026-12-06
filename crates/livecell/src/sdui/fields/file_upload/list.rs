//! 已上传文件列表的 DOM。有了这张列表，reorder、open、download、preview 与 delete 才有附着点。
//! 重排与删除经 `$field.reorder` / `$field.remove` 由服务端在合并视图上执行，按钮带文件 token 作身份，同一次渲染上的第二次点击仍落在它指的那个文件上。

use super::descriptor::{FileEntry, UploadedDescriptor};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind};
use crate::sdui::{Html, HtmlA, HtmlButton, HtmlDiv, HtmlImg, HtmlLi, HtmlSpan, HtmlUl, ToHtml};
use serde_json::Value;

const FILE_DELETE: &str = "kxed-file-delete";

/// 面板排布。`Grid` 与 `Compact` 只换列表的 class，条目结构三者一致。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FilePanelLayout {
    #[default]
    List,
    Grid,
    Compact,
}

impl FilePanelLayout {
    fn class(self) -> Option<&'static str> {
        match self {
            Self::List => None,
            Self::Grid => Some(ElementKind::FILE_LIST_GRID.default_classes()),
            Self::Compact => Some(ElementKind::FILE_LIST_COMPACT.default_classes()),
        }
    }
}

pub(super) struct FileLabels {
    pub(super) delete: String,
    pub(super) download: String,
    pub(super) move_up: String,
    pub(super) move_down: String,
}

/// 一次渲染里解析好的列表配置。URL 闭包以描述符为求值根，因此列表不需要认识存储布局。
pub(super) struct FileList {
    pub(super) name: String,
    /// `ClosureCtx::item_path` 换算后的字段名，只进 `$field.*` 参数。
    pub(super) target: String,
    /// 字段值是多文件数组，条目位置就是数组下标；否则删除即清空字段。
    pub(super) listed: bool,
    pub(super) layout: FilePanelLayout,
    pub(super) avatar: bool,
    pub(super) reorderable: bool,
    pub(super) openable: bool,
    pub(super) downloadable: bool,
    pub(super) previewable: bool,
    pub(super) deletable: bool,
    pub(super) file_url: Option<Closure<String>>,
    pub(super) preview_url: Option<Closure<String>>,
    pub(super) aspect_ratio: Option<String>,
    pub(super) labels: FileLabels,
}

impl FileList {
    pub(super) fn render(&self, ctx: &ClosureCtx<'_>, entries: &[FileEntry]) -> Html {
        if entries.is_empty() {
            return Html::default();
        }
        let mut list = HtmlUl::new().class(ElementKind::FILE_LIST.default_classes());
        if let Some(class) = self.layout.class() {
            list = list.class(class);
        }
        if self.avatar {
            list = list.class(ElementKind::FILE_AVATAR.default_classes());
        }
        for (index, entry) in entries.iter().enumerate() {
            list = list.child(match entry {
                FileEntry::Accepted(file) => self.item(ctx, file, index, entries.len()),
                FileEntry::Rejected { name, reason } => {
                    self.rejected(name, &ctx.sdui(reason), index)
                }
            });
        }
        list.to_html()
    }

    fn item(
        &self,
        ctx: &ClosureCtx<'_>,
        file: &UploadedDescriptor,
        index: usize,
        count: usize,
    ) -> Html {
        let record = file.record();
        let scoped = ctx.for_record(&record);
        let href =
            outbound(self.file_url.as_ref(), &scoped).or_else(|| file.url().map(str::to_string));
        let preview = outbound(self.preview_url.as_ref(), &scoped)
            .or_else(|| href.clone().filter(|_| file.is_image()));
        let mut item = HtmlLi::new()
            .class(ElementKind::FILE_ITEM.default_classes())
            .data(
                "livecell-key",
                format!("file:{}:{}", self.name, file.token()),
            );
        if self.previewable && file.is_image() {
            if let Some(source) = preview.filter(|source| !source.is_empty()) {
                let mut img = HtmlImg::new()
                    .class(ElementKind::FILE_PREVIEW.default_classes())
                    .src(source)
                    .alt(file.name())
                    .loading("lazy");
                if let Some(ratio) = self.aspect_ratio.as_deref().filter(|r| !r.is_empty()) {
                    img = img.data("aspect-ratio", ratio);
                }
                item = item.child(img);
            }
        }
        item = item.child(self.info(file, href.as_deref()));
        match self.actions(file, index, count, href.as_deref()) {
            Some(actions) => item.child(actions).to_html(),
            None => item.to_html(),
        }
    }

    fn info(&self, file: &UploadedDescriptor, href: Option<&str>) -> HtmlDiv {
        let name = match (self.openable, href) {
            (true, Some(href)) if !href.is_empty() => HtmlA::new()
                .class(ElementKind::FILE_NAME.default_classes())
                .href(href)
                .target("_blank")
                .rel("noopener noreferrer")
                .child(Html::text(file.name()))
                .to_html(),
            _ => HtmlSpan::new()
                .class(ElementKind::FILE_NAME.default_classes())
                .child(Html::text(file.name()))
                .to_html(),
        };
        HtmlDiv::new()
            .class(ElementKind::FILE_INFO.default_classes())
            .child(name)
            .child(
                HtmlSpan::new()
                    .class(ElementKind::FILE_META.default_classes())
                    .child(Html::text(&meta(file))),
            )
    }

    /// 一个动作都没有时整块省掉：空的动作容器会在紧凑排布里占出一段空白。
    fn actions(
        &self,
        file: &UploadedDescriptor,
        index: usize,
        count: usize,
        href: Option<&str>,
    ) -> Option<HtmlDiv> {
        let mut children: Vec<Html> = Vec::new();
        let identity = serde_json::json!({"token": file.token()});
        if self.reorderable && self.listed {
            if index > 0 {
                let params = serde_json::json!([self.target, index, -1, identity]);
                let up = self.wire(&self.labels.move_up, crate::sdui::FIELD_REORDER, params);
                children.push(up.to_html());
            }
            if index + 1 < count {
                let params = serde_json::json!([self.target, index, 1, identity]);
                let down = self.wire(&self.labels.move_down, crate::sdui::FIELD_REORDER, params);
                children.push(down.to_html());
            }
        }
        if self.downloadable {
            if let Some(href) = href.filter(|href| !href.is_empty()) {
                children.push(
                    HtmlA::new()
                        .class(ElementKind::FILE_ACTION.default_classes())
                        .href(href)
                        .download(file.name())
                        .child(Html::text(&self.labels.download))
                        .to_html(),
                );
            }
        }
        if self.deletable {
            children.push(self.delete(index, Some(identity)).to_html());
        }
        if children.is_empty() {
            return None;
        }
        Some(
            HtmlDiv::new()
                .class(ElementKind::FILE_ACTIONS.default_classes())
                .children(children),
        )
    }

    /// 被拒条目不外泄 token，删除按钮只能按位置删。删除带 danger 修饰 class，与下载等中性操作区分。
    fn delete(&self, index: usize, identity: Option<Value>) -> HtmlButton {
        let label = &self.labels.delete;
        if !self.listed {
            return self
                .wire(
                    label,
                    crate::sdui::FIELD_SELECT,
                    serde_json::json!([self.target, null]),
                )
                .class(FILE_DELETE);
        }
        let mut params = vec![Value::from(self.target.as_str()), Value::from(index)];
        params.extend(identity);
        self.wire(label, crate::sdui::FIELD_REMOVE, Value::Array(params))
            .class(FILE_DELETE)
    }

    fn wire(&self, label: &str, action: &str, params: Value) -> HtmlButton {
        HtmlButton::new()
            .r#type("button")
            .class(ElementKind::FILE_ACTION.default_classes())
            .aria("label", label)
            .data("livecell-click", action)
            .data("livecell-params", params.to_string())
            .child(Html::text(label))
    }

    fn rejected(&self, name: &str, reason: &str, index: usize) -> Html {
        let mut item = HtmlLi::new()
            .class(ElementKind::FILE_ITEM.default_classes())
            .class(ElementKind::FILE_REJECTED.default_classes())
            .role("alert");
        if !name.is_empty() {
            item = item.child(
                HtmlSpan::new()
                    .class(ElementKind::FILE_NAME.default_classes())
                    .child(Html::text(name)),
            );
        }
        item = item.child(
            HtmlSpan::new()
                .class(ElementKind::FILE_META.default_classes())
                .child(Html::text(reason)),
        );
        if self.deletable {
            item = item.child(
                HtmlDiv::new()
                    .class(ElementKind::FILE_ACTIONS.default_classes())
                    .child(self.delete(index, None)),
            );
        }
        item.to_html()
    }
}

/// URL 闭包的结果进 href 与 src 之前过 `is_safe_href`，闭包原样透传 token 时也拼不出脚本地址。
fn outbound(url: Option<&Closure<String>>, ctx: &ClosureCtx<'_>) -> Option<String> {
    url.map(|url| url.get(ctx))
        .filter(|url| crate::sdui::url::is_safe_href(url))
}

fn meta(file: &UploadedDescriptor) -> String {
    let size = human_size(file.size());
    if file.content_type().is_empty() {
        size
    } else {
        format!("{size} {}", file.content_type())
    }
}

/// 展示用的体积。保留一位小数即可，精确字节数对使用者没有意义。
fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}
