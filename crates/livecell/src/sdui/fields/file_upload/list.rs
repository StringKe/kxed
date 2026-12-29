//! 已上传文件列表的 DOM。有了这张列表，reorder、open、download、preview 与 delete 才有附着点。
//! 重排与删除经 `$field.reorder` / `$field.remove` 由服务端在合并视图上执行，按钮带文件 token 作身份，同一次渲染上的第二次点击仍落在它指的那个文件上。

use super::descriptor::{FileEntry, UploadedDescriptor};
use super::labels::FileLabels;
use crate::sdui::actions::Link;
use crate::sdui::fields::{
    CollectionIcon, icon_size, render_collection_action_button, render_collection_step_button,
};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, SchemaComponent, Size};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, view};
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
    pub(super) size: Size,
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
        sink.render(view! {
            <ul ..attrs>
                {Lazy::new(|s: &mut RenderSink<'_>| {
                    for (index, entry) in entries.iter().enumerate() {
                        match entry {
                            FileEntry::Accepted(file) => self.render_item(ctx, file, index, entries.len(), s),
                            FileEntry::Rejected { name, reason } => {
                                self.render_rejected(ctx, name, &ctx.sdui(reason), index, s);
                            }
                        }
                    }
                })}
            </ul>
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
        let (href, preview) = self.sources(ctx, file);
        let item_class = ElementKind::FILE_ITEM.default_classes();
        let item_key = self.item_key(file);
        let preview_class = ElementKind::FILE_PREVIEW.default_classes();
        let href_ref = href.as_deref();
        sink.render(view! {
            <li class=item_class data-livecell-key=item_key.as_str()>
                @match preview.as_deref() {
                    Some(source) => { <img class=preview_class src=source alt=file.name() loading="lazy"> },
                    None => { <span class="kxed-file-icon" aria-hidden="true">{crate::sdui::icons::file_text()}</span> },
                }
                {Lazy::new(|s: &mut RenderSink<'_>| {
                    self.render_info(file, href_ref, s);
                    self.render_actions(ctx, file, index, count, href_ref, s);
                })}
            </li>
        });
    }

    pub(super) fn item_key(&self, file: &UploadedDescriptor) -> String {
        format!("file:{}:{}", self.name, file.token())
    }

    /// 条目的访问地址与缩略图地址，空串当作没有。缩略图只给图片，没声明 `preview_url` 时退回访问地址。
    pub(super) fn sources(
        &self,
        ctx: &ClosureCtx<'_>,
        file: &UploadedDescriptor,
    ) -> (Option<String>, Option<String>) {
        let record = file.record();
        let scoped = ctx.for_record(&record);
        let filled = |url: Option<String>| url.filter(|url| !url.is_empty());
        let href = filled(
            outbound(self.file_url.as_ref(), &scoped).or_else(|| file.url().map(str::to_string)),
        );
        let preview = (self.previewable && file.is_image())
            .then(|| filled(outbound(self.preview_url.as_ref(), &scoped)).or_else(|| href.clone()))
            .flatten();
        (href, preview)
    }

    fn render_info(
        &self,
        file: &UploadedDescriptor,
        href: Option<&str>,
        sink: &mut RenderSink<'_>,
    ) {
        let info_class = ElementKind::FILE_INFO.default_classes();
        let name_class = ElementKind::FILE_NAME.default_classes();
        let meta_class = ElementKind::FILE_META.default_classes();
        let meta_text = meta(file);
        let link_href = self
            .openable
            .then(|| href.filter(|h| !h.is_empty()))
            .flatten();
        sink.render(view! {
            <div class=info_class>
                @match link_href {
                    Some(href) => {
                        <a class=name_class href=href target="_blank" rel="noopener noreferrer">
                            {file.name()}
                        </a>
                    },
                    None => {
                        <span class=name_class>{file.name()}</span>
                    },
                }
                <span class=meta_class>{meta_text.as_str()}</span>
            </div>
        });
    }

    /// 多于一条时每条至少能朝一个方向移动。
    pub(super) fn has_actions(&self, count: usize, href: Option<&str>) -> bool {
        let movable = self.reorderable && self.listed && count > 1;
        movable || (self.downloadable && href.is_some()) || self.deletable
    }

    /// 一个动作都没有时整块省掉：空的动作容器会在紧凑排布里占出一段空白。
    pub(super) fn render_actions(
        &self,
        ctx: &ClosureCtx<'_>,
        file: &UploadedDescriptor,
        index: usize,
        count: usize,
        href: Option<&str>,
        sink: &mut RenderSink<'_>,
    ) {
        let movable = self.reorderable && self.listed && count > 1;
        let download_href = self.downloadable.then_some(href).flatten();
        if !self.has_actions(count, href) {
            return;
        }
        let identity = serde_json::json!({"token": file.token()});
        let identity_ref = &identity;
        let actions_class = ElementKind::FILE_ACTIONS.default_classes();
        sink.render(view! {
            <div class=actions_class>
                @if movable {
                    {Lazy::new(|s: &mut RenderSink<'_>| {
                        let steps = [
                            (&self.labels.move_up, -1, index == 0),
                            (&self.labels.move_down, 1, index + 1 == count),
                        ];
                        for (label, direction, edge) in steps {
                            let params = serde_json::json!([self.target, index, direction, identity_ref]);
                            render_collection_step_button(
                                &label.named(ctx, file.name()),
                                direction,
                                edge,
                                self.size,
                                crate::sdui::FIELD_REORDER,
                                &params,
                                s,
                            );
                        }
                    })}
                }
                @match download_href {
                    Some(href) => {
                        {Lazy::new(|s: &mut RenderSink<'_>| {
                            // external：下载链接不走站内导航拦截。
                            // 和同组的图标键同高，下载也画成图标键。
                            Link::make(self.labels.download.named(ctx, file.name()), href.to_string())
                                .icon(crate::sdui::icons::download())
                                .hidden_label()
                                .subtle()
                                .color(crate::sdui::Color::Gray)
                                .size(icon_size(self.size))
                                .external()
                                .extra_attribute("download", file.name().to_string())
                                .render_schema(&ClosureCtx::empty(), s);
                        })}
                    },
                    None => {},
                }
                @if self.deletable {
                    {Lazy::new(|s: &mut RenderSink<'_>| {
                        self.render_delete(ctx, file.name(), index, Some(identity_ref.clone()), s);
                    })}
                }
            </div>
        });
    }

    /// 被拒条目不外泄 token，删除按钮只能按位置删。
    pub(super) fn render_delete(
        &self,
        ctx: &ClosureCtx<'_>,
        name: &str,
        index: usize,
        identity: Option<Value>,
        sink: &mut RenderSink<'_>,
    ) {
        let label = &self.labels.delete.named(ctx, name);
        if !self.listed {
            self.render_wire(
                label,
                CollectionIcon::Remove,
                crate::sdui::FIELD_SELECT,
                serde_json::json!([self.target, null]),
                sink,
            );
            return;
        }
        let mut params = vec![Value::from(self.target.as_str()), Value::from(index)];
        params.extend(identity);
        self.render_wire(
            label,
            CollectionIcon::Remove,
            crate::sdui::FIELD_REMOVE,
            Value::Array(params),
            sink,
        );
    }

    fn render_wire(
        &self,
        label: &str,
        icon: CollectionIcon,
        action: &str,
        params: Value,
        sink: &mut RenderSink<'_>,
    ) {
        render_collection_action_button(label, icon, self.size, action, &params, sink);
    }

    fn render_rejected(
        &self,
        ctx: &ClosureCtx<'_>,
        name: &str,
        reason: &str,
        index: usize,
        sink: &mut RenderSink<'_>,
    ) {
        let item_attrs = AttrBag::new()
            .class(ElementKind::FILE_ITEM.default_classes())
            .class(ElementKind::FILE_REJECTED.default_classes())
            .role("alert");
        let name_class = ElementKind::FILE_NAME.default_classes();
        let meta_class = ElementKind::FILE_META.default_classes();
        let actions_class = ElementKind::FILE_ACTIONS.default_classes();
        sink.render(view! {
            <li ..item_attrs>
                @if !name.is_empty() {
                    <span class=name_class>{name}</span>
                }
                <span class=meta_class>{reason}</span>
                @if self.deletable {
                    <div class=actions_class>
                        {Lazy::new(|s: &mut RenderSink<'_>| self.render_delete(ctx, name, index, None, s))}
                    </div>
                }
            </li>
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
pub(super) fn human_size(bytes: u64) -> String {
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
