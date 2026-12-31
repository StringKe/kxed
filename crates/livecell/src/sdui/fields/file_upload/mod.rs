//! 文件与图片上传字段。渲染的不只是一个 `<input type="file">`：字段值里的描述符先经 `descriptor` 判定，再由 `list` 还原成已上传文件列表，reorder、open、download、preview 与 delete 都挂在这张列表上。

mod accept;
mod builders;
pub(super) mod descriptor;
mod dropzone;
mod image;
mod labels;
mod list;
mod render;
mod status;
#[cfg(test)]
mod tests;
mod wall;

pub use accept::{DEFAULT_IMAGE_MIME_TYPES, IntoAccept};
pub use image::ImageUpload;
pub use list::FilePanelLayout;

use descriptor::{FilePolicy, TokenCheck};
use labels::{FileLabel, FileLabels};
use list::FileList;
use render::render_upload;

use crate::sdui::RenderSink;
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure, Size,
    field::Field,
    field_api::field_builders,
    validation::{Rule, is_empty_value},
};

/// 准入规则的 key，`validation_messages` 可按它覆盖被拒文案。
const RULE_KEY: &str = "file_upload";

/// 描述符的准入条件。`verify` 是应用自己的 token 签名校验；没有它且没有声明 `unverified` 时一律拒绝。
#[derive(Clone, Default)]
pub(super) struct Limits {
    pub(super) token_prefix: Option<Closure<String>>,
    pub(super) min_bytes: Option<Closure<u64>>,
    pub(super) max_bytes: Option<Closure<u64>>,
    pub(super) max_files: Option<Closure<usize>>,
    pub(super) accept: Option<Closure<Vec<String>>>,
    pub(super) images_only: Option<Closure<bool>>,
    pub(super) verify: Option<TokenCheck>,
    pub(super) unverified: bool,
}

impl Limits {
    pub(in crate::sdui::fields) fn resolve(&self, ctx: &ClosureCtx<'_>) -> FilePolicy {
        FilePolicy {
            token_prefix: self
                .token_prefix
                .as_ref()
                .map(|prefix| prefix.get(ctx))
                .filter(|prefix| !prefix.is_empty()),
            min_bytes: self.min_bytes.as_ref().map(|min| min.get(ctx)),
            max_bytes: self.max_bytes.as_ref().map(|max| max.get(ctx)),
            max_files: self.max_files.as_ref().map(|max| max.get(ctx)),
            accepted_types: self
                .accept
                .as_ref()
                .map(|accept| accept.get(ctx))
                .unwrap_or_default(),
            images_only: self
                .images_only
                .as_ref()
                .is_some_and(|images| images.get(ctx)),
            verify: self.verify.clone(),
            unverified: self.unverified,
            viewer: self.verify.as_ref().and(ctx.viewer()).cloned(),
        }
    }
}

/// 列表的可见能力与文案。URL 闭包以单条描述符为求值根，字段本身不认识存储布局。
pub(super) struct View {
    pub(super) layout: FilePanelLayout,
    pub(super) avatar: bool,
    pub(super) tile: bool,
    pub(super) reorderable: Closure<bool>,
    pub(super) openable: Closure<bool>,
    pub(super) downloadable: Closure<bool>,
    pub(super) previewable: Closure<bool>,
    pub(super) deletable: Closure<bool>,
    pub(super) file_url: Option<Closure<String>>,
    pub(super) preview_url: Option<Closure<String>>,
    pub(super) delete_label: Option<Closure<String>>,
    pub(super) download_label: Option<Closure<String>>,
    pub(super) move_up_label: Option<Closure<String>>,
    pub(super) move_down_label: Option<Closure<String>>,
}

impl View {
    pub(super) fn new() -> Self {
        Self {
            layout: FilePanelLayout::List,
            avatar: false,
            tile: false,
            reorderable: Closure::value(false),
            openable: Closure::value(false),
            downloadable: Closure::value(false),
            previewable: Closure::value(true),
            deletable: Closure::value(true),
            file_url: None,
            preview_url: None,
            delete_label: None,
            download_label: None,
            move_up_label: None,
            move_down_label: None,
        }
    }

    /// `interactive` 为假（字段禁用或只读）时不出重排与删除键，打开与下载照常。
    fn list(
        &self,
        ctx: &ClosureCtx<'_>,
        name: &str,
        listed: bool,
        interactive: bool,
        aspect_ratio: Option<String>,
        size: Size,
    ) -> FileList {
        FileList {
            name: name.to_string(),
            target: ctx.item_path(name),
            listed,
            layout: self.layout,
            avatar: self.avatar,
            reorderable: interactive && self.reorderable.get(ctx),
            openable: self.openable.get(ctx),
            downloadable: self.downloadable.get(ctx),
            previewable: self.previewable.get(ctx),
            deletable: interactive && self.deletable.get(ctx),
            file_url: self.file_url.clone(),
            preview_url: self.preview_url.clone(),
            aspect_ratio,
            size,
            labels: FileLabels {
                delete: FileLabel::resolve(
                    ctx,
                    self.delete_label.as_ref(),
                    "sdui-remove",
                    "sdui-remove-item",
                ),
                download: FileLabel::resolve(
                    ctx,
                    self.download_label.as_ref(),
                    "sdui-download",
                    "sdui-download-item",
                ),
                move_up: FileLabel::resolve(
                    ctx,
                    self.move_up_label.as_ref(),
                    "sdui-move-up",
                    "sdui-move-up-item",
                ),
                move_down: FileLabel::resolve(
                    ctx,
                    self.move_down_label.as_ref(),
                    "sdui-move-down",
                    "sdui-move-down-item",
                ),
            },
        }
    }
}

/// `FileUpload` 与 `ImageUpload` 共享的上传配置与渲染内核。
pub(super) struct UploadCore {
    pub(super) multiple: Closure<bool>,
    pub(super) append: Closure<bool>,
    pub(super) direct: bool,
    pub(super) upload_url: Option<Closure<String>>,
    pub(super) presign_url: Option<Closure<String>>,
    /// 图片墙给本次选中的图片显示本地预览；`without_local_preview` 关掉它。
    pub(super) local_preview: bool,
    /// 普通文件字段用整块拖放区作入口；图片字段始终是图片墙。
    pub(super) dropzone: bool,
    pub(super) limits: Limits,
    pub(super) view: View,
    pub(super) context: Vec<(Closure<String>, Closure<String>)>,
}

impl UploadCore {
    pub(super) fn new() -> Self {
        Self {
            multiple: Closure::value(false),
            append: Closure::value(false),
            direct: false,
            upload_url: None,
            presign_url: None,
            local_preview: true,
            dropzone: false,
            limits: Limits::default(),
            view: View::new(),
            context: Vec::new(),
        }
    }
}

#[derive(Default)]
pub(super) struct ImageHints {
    pub(super) aspect_ratio: Option<String>,
    pub(super) dimensions_hint: Option<String>,
}

/// 渲染层只把被拒描述符画成说明，store 原值仍会进 Validator 与 dehydrated，所以准入条件同时登记成一条字段规则；准入条件或 multiple 变化后都要重登。
pub(super) fn sync_upload_rule(field: &mut Field, core: &UploadCore) {
    let limits = core.limits.clone();
    let multiple = core.multiple.clone();
    field.rules.retain(|rule| rule.key() != RULE_KEY);
    field
        .rules
        .push(Rule::custom_with_key(RULE_KEY, move |value, ctx| {
            let Some(value) = value.filter(|_| !is_empty_value(value)) else {
                return Ok(());
            };
            match descriptor::violation(value, multiple.get(ctx), &limits.resolve(ctx)) {
                Some(reason) => Err(ctx.sdui(descriptor::rule_message(reason))),
                None => Ok(()),
            }
        }));
}

pub struct FileUpload {
    pub(super) field: Field,
    pub(super) core: UploadCore,
}

impl FileUpload {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TEXT_INPUT),
            core: UploadCore::new(),
        }
        .sync_rule()
    }

    pub fn new(name: impl IntoClosure<String>) -> Self {
        Self::make(name)
    }

    pub(super) fn sync_rule(mut self) -> Self {
        sync_upload_rule(&mut self.field, &self.core);
        self
    }

    pub(crate) fn render_with_context(
        &self,
        parent_ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        render_upload(&self.field, &self.core, None, parent_ctx, sink);
    }
}

field_builders!(FileUpload);
