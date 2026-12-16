//! 原生图片上传表单组件：基于 `FileUpload` 语义，默认限定常用图片 MIME 白名单，提供已有图片回显、本地选图实时缩略图预览、宽高/比例提示与一键移除。

use super::{
    render_upload, sync_upload_rule, FilePanelLayout, ImageHints, IntoAccept, UploadCore,
    DEFAULT_IMAGE_MIME_TYPES,
};
use crate::sdui::schema::{
    field::Field, field_api::field_builders, Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{RenderSink, Viewer};
use std::sync::Arc;

pub struct ImageUpload {
    pub(super) field: Field,
    core: UploadCore,
    aspect_ratio: Option<Closure<String>>,
    dimensions_hint: Option<Closure<String>>,
}

impl ImageUpload {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut core = UploadCore::new();
        core.limits.images_only = Some(Closure::value(true));
        core.limits.accept = Some(DEFAULT_IMAGE_MIME_TYPES.into_accept());
        core.local_preview = true;
        core.view.layout = FilePanelLayout::Grid;
        Self {
            field: Field::new(name, ElementKind::TEXT_INPUT),
            core,
            aspect_ratio: None,
            dimensions_hint: None,
        }
        .sync_rule()
    }

    pub fn new(name: impl IntoClosure<String>) -> Self {
        Self::make(name)
    }

    fn sync_rule(mut self) -> Self {
        sync_upload_rule(&mut self.field, &self.core);
        self
    }

    /// 覆盖默认图片 MIME 白名单（默认为 `image/jpeg`、`image/png`、`image/webp`、`image/gif`）。
    pub fn accept(mut self, accept: impl IntoAccept) -> Self {
        self.core.limits.accept = Some(accept.into_accept());
        self.sync_rule()
    }

    /// 推荐宽高比提示（如 `"16:9"`、`"1:1"`），同步标在缩略图容器与提示栏上。
    pub fn aspect_ratio(mut self, ratio: impl IntoClosure<String>) -> Self {
        self.aspect_ratio = Some(ratio.into_closure());
        self
    }

    /// 自定义推荐尺寸文案提示（如 `"800 × 600 px"`）。
    pub fn dimensions_hint(mut self, hint: impl IntoClosure<String>) -> Self {
        self.dimensions_hint = Some(hint.into_closure());
        self
    }

    /// 按像素宽高生成推荐尺寸提示。
    pub fn recommended_size(self, width: u32, height: u32) -> Self {
        self.dimensions_hint(format!("{width} × {height} px"))
    }

    /// 头像形态：单张图片、紧凑排布与方形缩略图。
    pub fn avatar(mut self) -> Self {
        self.core.view.avatar = true;
        self.core.view.layout = FilePanelLayout::Compact;
        self.multiple_if(false)
    }

    /// 关闭本地新选图片的即时 ObjectURL 缩略图预览。
    pub fn without_local_preview(mut self) -> Self {
        self.core.local_preview = false;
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

    pub fn multiple(self) -> Self {
        self.multiple_if(true)
    }

    pub fn multiple_if(mut self, multiple: impl IntoClosure<bool>) -> Self {
        self.core.multiple = multiple.into_closure();
        self.sync_rule()
    }

    pub fn max_files(mut self, max: impl IntoClosure<usize>) -> Self {
        self.core.limits.max_files = Some(max.into_closure());
        self.sync_rule()
    }

    pub fn keep_existing_files(self) -> Self {
        self.keep_existing_files_if(true)
    }

    pub fn keep_existing_files_if(mut self, keep: impl IntoClosure<bool>) -> Self {
        self.core.append = keep.into_closure();
        self
    }

    pub fn upload_url(mut self, url: impl IntoClosure<String>) -> Self {
        self.core.upload_url = Some(url.into_closure());
        self
    }

    pub fn presign_url(mut self, url: impl IntoClosure<String>) -> Self {
        self.core.direct = true;
        self.core.presign_url = Some(url.into_closure());
        self
    }

    pub fn direct(mut self) -> Self {
        self.core.direct = true;
        self
    }

    pub fn max_size(mut self, kilobytes: impl IntoClosure<u64>) -> Self {
        let kb = kilobytes.into_closure();
        self.core.limits.max_bytes =
            Some(Closure::new(move |ctx| kb.get(ctx).saturating_mul(1024)));
        self.sync_rule()
    }

    pub fn max_size_bytes(mut self, bytes: impl IntoClosure<usize>) -> Self {
        let bytes = bytes.into_closure();
        self.core.limits.max_bytes = Some(Closure::new(move |ctx| bytes.get(ctx) as u64));
        self.sync_rule()
    }

    pub fn min_size(mut self, kilobytes: impl IntoClosure<u64>) -> Self {
        let kb = kilobytes.into_closure();
        self.core.limits.min_bytes =
            Some(Closure::new(move |ctx| kb.get(ctx).saturating_mul(1024)));
        self.sync_rule()
    }

    pub fn min_size_bytes(mut self, bytes: impl IntoClosure<usize>) -> Self {
        let bytes = bytes.into_closure();
        self.core.limits.min_bytes = Some(Closure::new(move |ctx| bytes.get(ctx) as u64));
        self.sync_rule()
    }

    pub fn panel_layout(mut self, layout: FilePanelLayout) -> Self {
        self.core.view.layout = layout;
        self
    }

    pub fn reorderable(self) -> Self {
        self.reorderable_if(true)
    }

    pub fn reorderable_if(mut self, reorderable: impl IntoClosure<bool>) -> Self {
        self.core.view.reorderable = reorderable.into_closure();
        self
    }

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

    pub fn without_preview(self) -> Self {
        self.without_preview_if(true)
    }

    pub fn without_preview_if(mut self, off: impl IntoClosure<bool>) -> Self {
        let off = off.into_closure();
        self.core.view.previewable = Closure::new(move |ctx| !off.get(ctx));
        self
    }

    pub fn without_delete_button(self) -> Self {
        self.without_delete_button_if(true)
    }

    pub fn without_delete_button_if(mut self, off: impl IntoClosure<bool>) -> Self {
        let off = off.into_closure();
        self.core.view.deletable = Closure::new(move |ctx| !off.get(ctx));
        self
    }

    pub fn file_url(mut self, url: impl IntoClosure<String>) -> Self {
        self.core.view.file_url = Some(url.into_closure());
        self
    }

    pub fn preview_url(mut self, url: impl IntoClosure<String>) -> Self {
        self.core.view.preview_url = Some(url.into_closure());
        self
    }

    pub fn token_prefix(mut self, prefix: impl IntoClosure<String>) -> Self {
        self.core.limits.token_prefix = Some(prefix.into_closure());
        self.sync_rule()
    }

    pub fn verify_token(
        mut self,
        verify: impl Fn(&str, &Viewer) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.core.limits.verify = Some(Arc::new(verify));
        self.sync_rule()
    }

    pub fn unverified_tokens(mut self) -> Self {
        self.core.limits.unverified = true;
        self.sync_rule()
    }

    pub fn delete_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.core.view.delete_label = label.into_closure();
        self
    }

    pub fn download_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.core.view.download_label = label.into_closure();
        self
    }

    pub fn reorder_labels(
        mut self,
        up: impl IntoClosure<String>,
        down: impl IntoClosure<String>,
    ) -> Self {
        self.core.view.move_up_label = up.into_closure();
        self.core.view.move_down_label = down.into_closure();
        self
    }

    pub(crate) fn render_with_context(
        &self,
        parent_ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let hints = ImageHints {
            aspect_ratio: self.aspect_ratio.as_ref().map(|r| r.get(parent_ctx)),
            dimensions_hint: self.dimensions_hint.as_ref().map(|d| d.get(parent_ctx)),
        };
        render_upload(&self.field, &self.core, Some(hints), parent_ctx, sink);
    }
}

field_builders!(ImageUpload);
