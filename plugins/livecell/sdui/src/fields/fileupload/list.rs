//! 已上传文件列表的 DOM。有了这张列表，reorder、open、download、preview 与 delete
//! 才有附着点；重排与删除都把整条数组算好后经 `$field.select` 整体回写，
//! 因此路径带点号的嵌套字段同样成立，被拒绝的条目也会在这一步被洗掉。

use super::descriptor::{FileEntry, UploadedDescriptor};
use crate::schema::{Closure, ClosureCtx, ElementKind};
use crate::{Html, HtmlA, HtmlButton, HtmlDiv, HtmlImg, HtmlLi, HtmlSpan, HtmlUl, ToHtml};
use serde_json::Value;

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
    pub(super) multiple: bool,
    pub(super) layout: FilePanelLayout,
    pub(super) avatar: bool,
    pub(super) reorderable: bool,
    pub(super) openable: bool,
    pub(super) downloadable: bool,
    pub(super) previewable: bool,
    pub(super) deletable: bool,
    pub(super) file_url: Option<Closure<String>>,
    pub(super) preview_url: Option<Closure<String>>,
    pub(super) labels: FileLabels,
}

impl FileList {
    pub(super) fn render(&self, ctx: &ClosureCtx<'_>, entries: &[FileEntry]) -> Html {
        if entries.is_empty() {
            return Html::default();
        }
        let accepted: Vec<&UploadedDescriptor> = entries
            .iter()
            .filter_map(|entry| match entry {
                FileEntry::Accepted(file) => Some(file),
                FileEntry::Rejected { .. } => None,
            })
            .collect();
        let mut list = HtmlUl::new().class(ElementKind::FILE_LIST.default_classes());
        if let Some(class) = self.layout.class() {
            list = list.class(class);
        }
        if self.avatar {
            list = list.class(ElementKind::FILE_AVATAR.default_classes());
        }
        let mut index = 0;
        for entry in entries {
            list = match entry {
                FileEntry::Accepted(file) => {
                    let item = self.item(ctx, file, index, &accepted);
                    index += 1;
                    list.child(item)
                }
                FileEntry::Rejected { name, reason } => list.child(rejected(name, reason)),
            };
        }
        list.to_html()
    }

    fn item(
        &self,
        ctx: &ClosureCtx<'_>,
        file: &UploadedDescriptor,
        index: usize,
        accepted: &[&UploadedDescriptor],
    ) -> Html {
        let record = file.record();
        let scoped = ctx.for_record(&record);
        let href = outbound(self.file_url.as_ref(), &scoped);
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
                item = item.child(
                    HtmlImg::new()
                        .class(ElementKind::FILE_PREVIEW.default_classes())
                        .src(source)
                        .alt(file.name())
                        .loading("lazy"),
                );
            }
        }
        item = item.child(self.info(file, href.as_deref()));
        match self.actions(file, index, accepted, href.as_deref()) {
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
        accepted: &[&UploadedDescriptor],
        href: Option<&str>,
    ) -> Option<HtmlDiv> {
        let mut children: Vec<Html> = Vec::new();
        if self.reorderable && self.multiple {
            if index > 0 {
                let up = self.swap(index, index - 1, &self.labels.move_up, accepted);
                children.push(up.to_html());
            }
            if index + 1 < accepted.len() {
                let down = self.swap(index, index + 1, &self.labels.move_down, accepted);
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
            children.push(self.delete(index, accepted).to_html());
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

    fn swap(
        &self,
        index: usize,
        target: usize,
        label: &str,
        accepted: &[&UploadedDescriptor],
    ) -> HtmlButton {
        let mut values = records(accepted);
        values.swap(index, target);
        self.wire(label, Value::Array(values))
    }

    fn delete(&self, index: usize, accepted: &[&UploadedDescriptor]) -> HtmlButton {
        let value = if self.multiple {
            let mut values = records(accepted);
            values.remove(index);
            Value::Array(values)
        } else {
            Value::Null
        };
        self.wire(&self.labels.delete, value)
    }

    fn wire(&self, label: &str, value: Value) -> HtmlButton {
        let params = serde_json::to_string(&(self.name.as_str(), value))
            .expect("file upload params serialize");
        HtmlButton::new()
            .r#type("button")
            .class(ElementKind::FILE_ACTION.default_classes())
            .aria("label", label)
            .data("livecell-click", crate::FIELD_SELECT)
            .data("livecell-params", params)
            .child(Html::text(label))
    }
}

/// URL 闭包的结果进 href 与 src 之前过 `safe_href`，闭包原样透传 token 时也拼不出脚本地址。
fn outbound(url: Option<&Closure<String>>, ctx: &ClosureCtx<'_>) -> Option<String> {
    url.map(|url| url.get(ctx))
        .filter(|url| crate::url::safe_href(url))
}

fn records(accepted: &[&UploadedDescriptor]) -> Vec<Value> {
    accepted.iter().map(|file| file.record()).collect()
}

fn rejected(name: &str, reason: &str) -> Html {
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
    item.child(
        HtmlSpan::new()
            .class(ElementKind::FILE_META.default_classes())
            .child(Html::text(reason)),
    )
    .to_html()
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
