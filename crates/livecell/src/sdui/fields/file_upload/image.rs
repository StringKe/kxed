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

    super::builders::upload_builders!();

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
