//! 图片字段的图片墙：图片直接占方块，加号方块排在最后，提示在方块右侧。条目的重排、下载与删除沿用 `FileList` 的动作。
//! 方块里不出文件名、大小和类型；访问地址取不到时方块里是一枚图片占位图标，文件名留给读屏。

use super::descriptor::{FileEntry, FilePolicy, UploadedDescriptor};
use super::list::FileList;
use super::{ImageHints, dropzone, status};
use crate::sdui::actions::ActionIcon;
use crate::sdui::fields::{icon_size, local_button_html};
use crate::sdui::schema::{ClosureCtx, Color, ElementKind};
use crate::sdui::{Lazy, PreEscaped, RenderSink, icons, view};

pub(super) struct Wall<'a> {
    pub(super) multiple: bool,
    /// 还能再选文件：字段可交互，且追加模式没到数量上限。
    pub(super) pickable: bool,
    pub(super) local_preview: bool,
    pub(super) tile: bool,
    pub(super) policy: &'a FilePolicy,
    pub(super) hints: Option<&'a ImageHints>,
}

impl FileList {
    /// `"3:4"` 这样的比例换成宽除以高。没声明或写法不对时方块是正方形，图片完整显示不裁切。
    fn tile_ratio(&self) -> Option<f64> {
        let (width, height) = self.aspect_ratio.as_deref()?.split_once([':', '/'])?;
        let width = width.trim().parse::<f64>().ok()?;
        let height = height.trim().parse::<f64>().ok()?;
        let ratio = width / height;
        (width > 0.0 && height > 0.0 && ratio.is_finite()).then_some(ratio)
    }

    pub(super) fn render_wall(
        &self,
        ctx: &ClosureCtx<'_>,
        entries: &[FileEntry],
        wall: &Wall<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let ratio = self.tile_ratio();
        // 方块高度固定，宽度由比例算出，所以比例只以自定义属性的形式下发，尺寸仍由样式定。
        let style = format!("--kxed-tile-ratio:{:.4}", ratio.unwrap_or(1.0));
        let fit = if ratio.is_some() || self.avatar {
            "cover"
        } else {
            "contain"
        };
        let add = wall.pickable && (wall.multiple || entries.is_empty());
        let add_label = ctx.sdui("sdui-upload-add-image");
        sink.render(view! {
            <div class="kxed-image-wall" style=style.as_str() data-fit=fit>
                @if !entries.is_empty() {
                    <ul class="kxed-image-wall-list">
                        {Lazy::new(|s: &mut RenderSink<'_>| {
                            for (index, entry) in entries.iter().enumerate() {
                                match entry {
                                    FileEntry::Accepted(file) => {
                                        self.render_tile(ctx, file, index, entries.len(), wall, s);
                                    }
                                    FileEntry::Rejected { name, reason } => {
                                        self.render_rejected_tile(ctx, name, &ctx.sdui(reason), index, s);
                                    }
                                }
                            }
                        })}
                    </ul>
                }
                @if wall.pickable {
                    <ul class="kxed-image-wall-list kxed-upload-pending">
                        <template x-for="item in items" x-bind:key="item.id">
                            <li class="kxed-image-tile kxed-upload-pending-item">
                                <img class="kxed-image-tile-local" x-show="item.url" x-bind:src="item.url" x-bind:alt="item.name">
                                {Lazy::new(|s: &mut RenderSink<'_>| status::render_tile_progress("item.name", s))}
                            </li>
                        </template>
                    </ul>
                }
                @if add {
                    <button
                        type="button"
                        class="kxed-image-tile kxed-image-add"
                        aria-label=add_label.as_str()
                        x-on:click="pick()"
                        x-bind:disabled="uploading"
                    >
                        {icons::plus()}
                    </button>
                }
                @if wall.pickable {
                    {Lazy::new(|s: &mut RenderSink<'_>| {
                        dropzone::render_hint(ctx, wall.policy, wall.hints, wall.multiple, s);
                    })}
                }
            </div>
        });
    }

    fn render_tile(
        &self,
        ctx: &ClosureCtx<'_>,
        file: &UploadedDescriptor,
        index: usize,
        count: usize,
        wall: &Wall<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let (href, preview) = self.sources(ctx, file);
        let source = preview.as_deref();
        let link = href.as_deref().or(source);
        let key = self.item_key(file);
        // 单图字段换图在原方块上进行：成功前原图不动，进度盖在原图上。
        let in_place = !wall.multiple && wall.pickable;
        // 平铺格右上角只留删除键；删不了时仍给替换键，否则换不了图。
        let replace = (in_place && !(wall.tile && self.deletable)).then(|| {
            let label = ctx.sdui("sdui-upload-replace");
            let button = ActionIcon::make(label, icons::arrow_left_right())
                .subtle()
                .color(Color::Gray)
                .size(icon_size(self.size));
            local_button_html(button, "pick()", &[])
        });
        let has_actions = replace.is_some() || self.has_actions(count, href.as_deref());
        let href_ref = href.as_deref();
        sink.render(view! {
            <li class="kxed-image-tile" data-livecell-key=key.as_str() data-upload-token=file.token()>
                @match (source, link) {
                    (Some(source), Some(link)) => {
                        <a class="kxed-image-tile-view" href=link target="_blank" rel="noopener noreferrer">
                            <img src=source alt=file.name() loading="lazy">
                        </a>
                    },
                    _ => {
                        <span class="kxed-image-tile-view" role="img" aria-label=file.name()>{icons::image()}</span>
                    },
                }
                @if wall.local_preview {
                    // 刚传上来的图先用浏览器手里的那份显示：存储地址不变或还没有访问地址时，服务端给的图不会变。
                    <img class="kxed-image-tile-fresh" alt="" x-show="freshUrl($el)" x-cloak="" x-bind:src="freshUrl($el)">
                }
                @if in_place {
                    {Lazy::new(|s: &mut RenderSink<'_>| status::render_tile_progress("fileNames()", s))}
                }
                @if has_actions {
                    <div class="kxed-image-tile-actions">
                        @match replace.as_deref() {
                            Some(html) => { {PreEscaped(html)} },
                            None => {},
                        }
                        {Lazy::new(|s: &mut RenderSink<'_>| {
                            self.render_actions(ctx, file, index, count, href_ref, s);
                        })}
                    </div>
                }
            </li>
        });
    }

    /// 被拒条目不外泄 token，方块里只写原因，删除键按位置删。
    fn render_rejected_tile(
        &self,
        ctx: &ClosureCtx<'_>,
        name: &str,
        reason: &str,
        index: usize,
        sink: &mut RenderSink<'_>,
    ) {
        let rejected = ElementKind::FILE_REJECTED.default_classes();
        let actions_class = ElementKind::FILE_ACTIONS.default_classes();
        sink.render(view! {
            <li class=format!("kxed-image-tile {rejected}") role="alert">
                <span class="kxed-image-tile-reason">{reason}</span>
                @if self.deletable {
                    <div class="kxed-image-tile-actions">
                        <div class=actions_class>
                            {Lazy::new(|s: &mut RenderSink<'_>| self.render_delete(ctx, name, index, None, s))}
                        </div>
                    </div>
                }
            </li>
        });
    }
}
