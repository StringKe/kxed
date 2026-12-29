//! 文件上传字段的链式 builder。准入条件、上传端点、列表能力与文案在这里声明，渲染路径只读解析后的结果。

use super::{FilePanelLayout, FileUpload, IntoAccept};
use crate::sdui::Viewer;
use crate::sdui::schema::{Closure, IntoClosure};
use std::sync::Arc;

macro_rules! upload_builders {
    () => {
        pub fn multiple(self) -> Self {
            self.multiple_if(true)
        }

        pub fn multiple_if(mut self, multiple: impl IntoClosure<bool>) -> Self {
            self.core.multiple = multiple.into_closure();
            self.sync_rule()
        }

        /// 多文件模式下的最大文件数量上限，前后端双端校验。
        pub fn max_files(mut self, max: impl IntoClosure<usize>) -> Self {
            self.core.limits.max_files = Some(max.into_closure());
            self.sync_rule()
        }

        /// 新上传的文件追加到已有列表末尾，而不是整体替换。只对 `multiple` 成立。
        pub fn keep_existing_files(self) -> Self {
            self.keep_existing_files_if(true)
        }

        pub fn keep_existing_files_if(mut self, keep: impl IntoClosure<bool>) -> Self {
            self.core.append = keep.into_closure();
            self
        }

        /// 服务端 Multipart 上传端点。非安全协议（如 `javascript:`）在渲染期被自动忽略。
        pub fn upload_url(mut self, url: impl IntoClosure<String>) -> Self {
            self.core.upload_url = Some(url.into_closure());
            self
        }

        /// 直传签名 URL 获取端点，同时开启浏览器直传模式。非安全协议在渲染期被自动忽略。
        pub fn presign_url(mut self, url: impl IntoClosure<String>) -> Self {
            self.core.direct = true;
            self.core.presign_url = Some(url.into_closure());
            self
        }

        /// 浏览器把字节直接 PUT 进对象存储，不经过本进程：需要 host 提供能签名的 `ObjectStoreUploads`。
        /// 回报的对象经服务端核对后换成普通上传 token，字段照常挂 `verify_token` 校验它。
        pub fn direct(mut self) -> Self {
            self.core.direct = true;
            self
        }

        /// 附带服务端可信上传上下文键值（渲染期求值并留存在服务端，交由 `UploadHandler::new_with_ctx` 或 `current_upload_ctx()` 读取）。
        pub fn upload_context(
            mut self,
            key: impl IntoClosure<String>,
            value: impl IntoClosure<String>,
        ) -> Self {
            self.core
                .context
                .push((key.into_closure(), value.into_closure()));
            self
        }

        /// 单文件体积上限，单位 KB。超限的描述符渲染成被拒说明，前后端同步拦截。
        pub fn max_size(mut self, kilobytes: impl IntoClosure<u64>) -> Self {
            let kb = kilobytes.into_closure();
            self.core.limits.max_bytes =
                Some(Closure::new(move |ctx| kb.get(ctx).saturating_mul(1024)));
            self.sync_rule()
        }

        /// 单文件体积上限，单位字节，前后端双端校验。
        pub fn max_size_bytes(mut self, bytes: impl IntoClosure<usize>) -> Self {
            let bytes = bytes.into_closure();
            self.core.limits.max_bytes = Some(Closure::new(move |ctx| bytes.get(ctx) as u64));
            self.sync_rule()
        }

        /// 单文件体积下限，单位 KB。
        pub fn min_size(mut self, kilobytes: impl IntoClosure<u64>) -> Self {
            let kb = kilobytes.into_closure();
            self.core.limits.min_bytes =
                Some(Closure::new(move |ctx| kb.get(ctx).saturating_mul(1024)));
            self.sync_rule()
        }

        /// 单文件体积下限，单位字节。
        pub fn min_size_bytes(mut self, bytes: impl IntoClosure<usize>) -> Self {
            let bytes = bytes.into_closure();
            self.core.limits.min_bytes = Some(Closure::new(move |ctx| bytes.get(ctx) as u64));
            self.sync_rule()
        }

        pub fn panel_layout(mut self, layout: FilePanelLayout) -> Self {
            self.core.view.layout = layout;
            self
        }

        /// 列表内上移下移。拖拽需要额外的浏览器依赖，这里只提供按钮排序。
        pub fn reorderable(self) -> Self {
            self.reorderable_if(true)
        }

        pub fn reorderable_if(mut self, reorderable: impl IntoClosure<bool>) -> Self {
            self.core.view.reorderable = reorderable.into_closure();
            self
        }

        /// 文件名渲染成新标签页打开的链接，需要先声明 `file_url`。
        pub fn openable(self) -> Self {
            self.openable_if(true)
        }

        pub fn openable_if(mut self, openable: impl IntoClosure<bool>) -> Self {
            self.core.view.openable = openable.into_closure();
            self
        }

        pub fn downloadable(self) -> Self {
            self.downloadable_if(true)
        }

        pub fn downloadable_if(mut self, downloadable: impl IntoClosure<bool>) -> Self {
            self.core.view.downloadable = downloadable.into_closure();
            self
        }

        /// 图片条目不渲染缩略图，默认渲染。
        pub fn without_preview(self) -> Self {
            self.without_preview_if(true)
        }

        pub fn without_preview_if(mut self, off: impl IntoClosure<bool>) -> Self {
            let off = off.into_closure();
            self.core.view.previewable = Closure::new(move |ctx| !off.get(ctx));
            self
        }

        /// 条目不带删除按钮，默认带。它只决定渲染：浏览器移除的描述符照样不在提交面里，附件不允许删除时要在 service 里按记录原值复核。
        pub fn without_delete_button(self) -> Self {
            self.without_delete_button_if(true)
        }

        pub fn without_delete_button_if(mut self, off: impl IntoClosure<bool>) -> Self {
            let off = off.into_closure();
            self.core.view.deletable = Closure::new(move |ctx| !off.get(ctx));
            self
        }

        /// 由描述符算出访问 URL。闭包以单条描述符为求值根，`ctx.get("token")` 取签发 token。
        /// 不声明它时 open、download 与非同源预览都不渲染，因为字段不认识存储布局。
        pub fn file_url(mut self, url: impl IntoClosure<String>) -> Self {
            self.core.view.file_url = Some(url.into_closure());
            self
        }

        /// 缩略图 URL，求值方式同 `file_url`。不声明时图片条目退回 `file_url`。
        pub fn preview_url(mut self, url: impl IntoClosure<String>) -> Self {
            self.core.view.preview_url = Some(url.into_closure());
            self
        }

        /// 签发 token 必须带的前缀。它是最便宜的一道形状校验，防止别处的 token 被贴进来。
        pub fn token_prefix(mut self, prefix: impl IntoClosure<String>) -> Self {
            self.core.limits.token_prefix = Some(prefix.into_closure());
            self.sync_rule()
        }

        /// 应用自己的 token 校验，例如 `ObjectStoreUploads::verifier()` 按 viewer 租户验签。结构检查始终先跑且不可关闭，渲染或校验时拿不到可信 viewer 的条目一律拒绝。
        /// 字段值是浏览器可写的，没有它也没有 `unverified_tokens` 时任何条目都被拒绝。
        pub fn verify_token(
            mut self,
            verify: impl Fn(&str, &Viewer) -> bool + Send + Sync + 'static,
        ) -> Self {
            self.core.limits.verify = Some(Arc::new(verify));
            self.sync_rule()
        }

        /// 显式接受只过结构检查、没有签名的 token：只用于单用户演示，或 token 本身不授予任何访问的应用。
        pub fn unverified_tokens(mut self) -> Self {
            self.core.limits.unverified = true;
            self.sync_rule()
        }

        pub fn delete_label(mut self, label: impl IntoClosure<String>) -> Self {
            self.core.view.delete_label = Some(label.into_closure());
            self
        }

        pub fn download_label(mut self, label: impl IntoClosure<String>) -> Self {
            self.core.view.download_label = Some(label.into_closure());
            self
        }

        pub fn reorder_labels(
            mut self,
            up: impl IntoClosure<String>,
            down: impl IntoClosure<String>,
        ) -> Self {
            self.core.view.move_up_label = Some(up.into_closure());
            self.core.view.move_down_label = Some(down.into_closure());
            self
        }
    };
}
pub(super) use upload_builders;

impl FileUpload {
    upload_builders!();

    /// MIME 类型或扩展名白名单（如 `"image/*"` 或 `&["image/png", ".pdf"]`）。
    /// 前端在提交前拦截不符的文件，后端在渲染与 `Validator` 中同步复核；真实字节类型仍须由 UploadHandler 或 `verify_token` 校验。
    pub fn accept(mut self, accept: impl IntoAccept) -> Self {
        self.core.limits.accept = Some(accept.into_accept());
        self.sync_rule()
    }

    /// 入口改成整块拖放区：适合大文件、一次传多个文件和导入。不声明时入口是一个按钮，占一行。
    /// 两种入口都接拖进字段区域的文件；图片字段始终是图片墙，这个声明对它不起作用。
    pub fn dropzone(mut self) -> Self {
        self.core.dropzone = true;
        self
    }

    /// 只接受图片：入口换成图片墙，accept 补 image/*，非 image/* 的描述符渲染成被拒说明，字段校验同时报错。
    /// `content_type` 同样是客户端可写的，真实类型要在 UploadHandler 或 `verify_token` 里按字节判定。
    pub fn image(self) -> Self {
        self.image_if(true)
    }

    pub fn image_if(mut self, images: impl IntoClosure<bool>) -> Self {
        self.core.limits.images_only = Some(images.into_closure());
        self.sync_rule()
    }

    /// 头像形态：单张图片、紧凑排布，预览渲染成方形缩略图。
    pub fn avatar(mut self) -> Self {
        self.core.view.avatar = true;
        self.core.view.layout = FilePanelLayout::Compact;
        self.image().multiple_if(false)
    }
}
