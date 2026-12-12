//! 已上传文件列表的 DOM。有了这张列表，reorder、open、download、preview 与 delete 才有附着点。
//! 重排与删除经 `$field.reorder` / `$field.remove` 由服务端在合并视图上执行，按钮带文件 token 作身份，同一次渲染上的第二次点击仍落在它指的那个文件上。

use super::descriptor::{FileEntry, UploadedDescriptor};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind};
use crate::sdui::{write_el, write_void_el, AttrBag, AttrBagExt, RenderSink};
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
    pub(super) fn render(
        &self,
        ctx: &ClosureCtx<'_>,
        entries: &[FileEntry],
        sink: &mut RenderSink<'_>,
    ) {
        if entries.is_empty() {
            return;
        }
        let mut attrs = AttrBag::new().class(ElementKind::FILE_LIST.default_classes());
        if let Some(class) = self.layout.class() {
            attrs = attrs.class(class);
        }
        if self.avatar {
            attrs = attrs.class(ElementKind::FILE_AVATAR.default_classes());
        }
        write_el(sink, "ul", &attrs, |s| {
            for (index, entry) in entries.iter().enumerate() {
                match entry {
                    FileEntry::Accepted(file) => self.render_item(ctx, file, index, entries.len(), s),
                    FileEntry::Rejected { name, reason } => {
                        self.render_rejected(name, &ctx.sdui(reason), index, s);
                    }
                }
            }
        });
    }

    fn render_item(
        &self,
        ctx: &ClosureCtx<'_>,
        file: &UploadedDescriptor,
        index: usize,
        count: usize,
        sink: &mut RenderSink<'_>,
    ) {
        let record = file.record();
        let scoped = ctx.for_record(&record);
        let href =
            outbound(self.file_url.as_ref(), &scoped).or_else(|| file.url().map(str::to_string));
        let preview = outbound(self.preview_url.as_ref(), &scoped)
            .or_else(|| href.clone().filter(|_| file.is_image()));
        let item_attrs = AttrBag::new()
            .class(ElementKind::FILE_ITEM.default_classes())
            .data(
                "livecell-key",
                format!("file:{}:{}", self.name, file.token()),
            );
        write_el(sink, "li", &item_attrs, |s| {
            if self.previewable && file.is_image() {
                if let Some(source) = preview.filter(|source| !source.is_empty()) {
                    let mut img_attrs = AttrBag::new()
                        .class(ElementKind::FILE_PREVIEW.default_classes())
                        .attr("src", source)
                        .attr("alt", file.name())
                        .attr("loading", "lazy");
                    if let Some(ratio) = self.aspect_ratio.as_deref().filter(|r| !r.is_empty()) {
                        img_attrs = img_attrs.data("aspect-ratio", ratio);
                    }
                    write_void_el(s.buf, "img", &img_attrs);
                }
            }
            self.render_info(file, href.as_deref(), s);
            self.render_actions(file, index, count, href.as_deref(), s);
        });
    }

    fn render_info(
        &self,
        file: &UploadedDescriptor,
        href: Option<&str>,
        sink: &mut RenderSink<'_>,
    ) {
        let info_attrs = AttrBag::new().class(ElementKind::FILE_INFO.default_classes());
        write_el(sink, "div", &info_attrs, |s| {
            match (self.openable, href) {
                (true, Some(href)) if !href.is_empty() => {
                    let a_attrs = AttrBag::new()
                        .class(ElementKind::FILE_NAME.default_classes())
                        .attr("href", href)
                        .attr("target", "_blank")
                        .attr("rel", "noopener noreferrer");
                    write_el(s, "a", &a_attrs, |s2| s2.buf.push_escaped(file.name()));
                }
                _ => {
                    let span_attrs = AttrBag::new().class(ElementKind::FILE_NAME.default_classes());
                    write_el(s, "span", &span_attrs, |s2| s2.buf.push_escaped(file.name()));
                }
            }
            let meta_attrs = AttrBag::new().class(ElementKind::FILE_META.default_classes());
            let meta_text = meta(file);
            write_el(s, "span", &meta_attrs, |s2| s2.buf.push_escaped(&meta_text));
        });
    }

    /// 一个动作都没有时整块省掉：空的动作容器会在紧凑排布里占出一段空白。
    fn render_actions(
        &self,
        file: &UploadedDescriptor,
        index: usize,
        count: usize,
        href: Option<&str>,
        sink: &mut RenderSink<'_>,
    ) {
        let can_up = self.reorderable && self.listed && index > 0;
        let can_down = self.reorderable && self.listed && index + 1 < count;
        let download_href = self
            .downloadable
            .then(|| href.filter(|h| !h.is_empty()))
            .flatten();
        if !can_up && !can_down && download_href.is_none() && !self.deletable {
            return;
        }
        let identity = serde_json::json!({"token": file.token()});
        let attrs = AttrBag::new().class(ElementKind::FILE_ACTIONS.default_classes());
        write_el(sink, "div", &attrs, |s| {
            if can_up {
                let params = serde_json::json!([self.target, index, -1, identity]);
                self.render_wire(&self.labels.move_up, crate::sdui::FIELD_REORDER, params, None, s);
            }
            if can_down {
                let params = serde_json::json!([self.target, index, 1, identity]);
                self.render_wire(
                    &self.labels.move_down,
                    crate::sdui::FIELD_REORDER,
                    params,
                    None,
                    s,
                );
            }
            if let Some(href) = download_href {
                let a_attrs = AttrBag::new()
                    .class(ElementKind::FILE_ACTION.default_classes())
                    .attr("href", href)
                    .attr("download", file.name());
                write_el(s, "a", &a_attrs, |s2| {
                    s2.buf.push_escaped(&self.labels.download);
                });
            }
            if self.deletable {
                self.render_delete(index, Some(identity), s);
            }
        });
    }

    /// 被拒条目不外泄 token，删除按钮只能按位置删。删除带 danger 修饰 class，与下载等中性操作区分。
    fn render_delete(&self, index: usize, identity: Option<Value>, sink: &mut RenderSink<'_>) {
        let label = &self.labels.delete;
        if !self.listed {
            self.render_wire(
                label,
                crate::sdui::FIELD_SELECT,
                serde_json::json!([self.target, null]),
                Some(FILE_DELETE),
                sink,
            );
            return;
        }
        let mut params = vec![Value::from(self.target.as_str()), Value::from(index)];
        params.extend(identity);
        self.render_wire(
            label,
            crate::sdui::FIELD_REMOVE,
            Value::Array(params),
            Some(FILE_DELETE),
            sink,
        );
    }

    fn render_wire(
        &self,
        label: &str,
        action: &str,
        params: Value,
        extra_class: Option<&str>,
        sink: &mut RenderSink<'_>,
    ) {
        let mut attrs = AttrBag::new()
            .attr("type", "button")
            .class(ElementKind::FILE_ACTION.default_classes())
            .aria("label", label)
            .data("livecell-click", action)
            .data("livecell-params", params.to_string());
        if let Some(class) = extra_class {
            attrs = attrs.class(class);
        }
        write_el(sink, "button", &attrs, |s| s.buf.push_escaped(label));
    }

    fn render_rejected(
        &self,
        name: &str,
        reason: &str,
        index: usize,
        sink: &mut RenderSink<'_>,
    ) {
        let item_attrs = AttrBag::new()
            .class(ElementKind::FILE_ITEM.default_classes())
            .class(ElementKind::FILE_REJECTED.default_classes())
            .role("alert");
        write_el(sink, "li", &item_attrs, |s| {
            if !name.is_empty() {
                let name_attrs = AttrBag::new().class(ElementKind::FILE_NAME.default_classes());
                write_el(s, "span", &name_attrs, |s2| s2.buf.push_escaped(name));
            }
            let meta_attrs = AttrBag::new().class(ElementKind::FILE_META.default_classes());
            write_el(s, "span", &meta_attrs, |s2| s2.buf.push_escaped(reason));
            if self.deletable {
                let actions_attrs =
                    AttrBag::new().class(ElementKind::FILE_ACTIONS.default_classes());
                write_el(s, "div", &actions_attrs, |s2| {
                    self.render_delete(index, None, s2);
                });
            }
        });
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
