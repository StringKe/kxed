//! 文件上传字段。渲染的不只是一个 `<input type="file">`：字段值里的描述符先经 `descriptor` 判定，再由 `list` 还原成已上传文件列表，reorder、open、download、preview 与 delete 都挂在这张列表上。

mod builders;
mod descriptor;
mod list;
mod status;
#[cfg(test)]
mod tests;

pub use list::FilePanelLayout;

use descriptor::{FilePolicy, TokenCheck};
use list::{FileLabels, FileList};

use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    nested::{register_direct_upload, register_rendered},
    validation::{is_empty_value, Rule},
    Closure, ClosureCtx, ElementKind, IntoClosure, PreparedField,
};
use crate::sdui::store::rendered::RenderedCollection;
use crate::sdui::{Html, HtmlDiv, HtmlInput, ToHtml};

/// 准入规则的 key，`validation_messages` 可按它覆盖被拒文案。
const RULE_KEY: &str = "file_upload";

/// 描述符的准入条件。`verify` 是应用自己的 token 签名校验；没有它且没有声明 `unverified` 时一律拒绝。
#[derive(Clone, Default)]
struct Limits {
    token_prefix: Option<Closure<String>>,
    min_size: Option<Closure<u64>>,
    max_size: Option<Closure<u64>>,
    images_only: Option<Closure<bool>>,
    verify: Option<TokenCheck>,
    unverified: bool,
}

impl Limits {
    fn resolve(&self, ctx: &ClosureCtx<'_>) -> FilePolicy {
        FilePolicy {
            token_prefix: self
                .token_prefix
                .as_ref()
                .map(|prefix| prefix.get(ctx))
                .filter(|prefix| !prefix.is_empty()),
            min_bytes: kilobytes(&self.min_size, ctx),
            max_bytes: kilobytes(&self.max_size, ctx),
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

fn kilobytes(value: &Option<Closure<u64>>, ctx: &ClosureCtx<'_>) -> Option<u64> {
    Some(value.as_ref()?.get(ctx).saturating_mul(1024))
}

/// 列表的可见能力与文案。URL 闭包以单条描述符为求值根，字段本身不认识存储布局。
struct View {
    layout: FilePanelLayout,
    avatar: bool,
    reorderable: Closure<bool>,
    openable: Closure<bool>,
    downloadable: Closure<bool>,
    previewable: Closure<bool>,
    deletable: Closure<bool>,
    file_url: Option<Closure<String>>,
    preview_url: Option<Closure<String>>,
    delete_label: Closure<String>,
    download_label: Closure<String>,
    move_up_label: Closure<String>,
    move_down_label: Closure<String>,
}

impl View {
    fn new() -> Self {
        Self {
            layout: FilePanelLayout::List,
            avatar: false,
            reorderable: Closure::value(false),
            openable: Closure::value(false),
            downloadable: Closure::value(false),
            previewable: Closure::value(true),
            deletable: Closure::value(true),
            file_url: None,
            preview_url: None,
            delete_label: crate::sdui::i18n::msg("sdui-remove"),
            download_label: crate::sdui::i18n::msg("sdui-download"),
            move_up_label: crate::sdui::i18n::msg("sdui-move-up"),
            move_down_label: crate::sdui::i18n::msg("sdui-move-down"),
        }
    }

    /// `interactive` 为假（字段禁用或只读）时不出重排与删除键，打开与下载照常。
    fn list(&self, ctx: &ClosureCtx<'_>, name: &str, listed: bool, interactive: bool) -> FileList {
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
            labels: FileLabels {
                delete: self.delete_label.get(ctx),
                download: self.download_label.get(ctx),
                move_up: self.move_up_label.get(ctx),
                move_down: self.move_down_label.get(ctx),
            },
        }
    }
}

pub struct FileUpload {
    pub(super) field: Field,
    accept: Option<Closure<String>>,
    multiple: Closure<bool>,
    append: Closure<bool>,
    direct: bool,
    limits: Limits,
    view: View,
}

impl FileUpload {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TEXT_INPUT),
            accept: None,
            multiple: Closure::value(false),
            append: Closure::value(false),
            direct: false,
            limits: Limits::default(),
            view: View::new(),
        }
        .sync_rule()
    }

    /// 渲染层只把被拒描述符画成说明，store 原值仍会进 Validator 与 dehydrated，所以准入条件同时登记成一条字段规则；准入条件或 multiple 变化后都要重登。
    fn sync_rule(mut self) -> Self {
        let limits = self.limits.clone();
        let multiple = self.multiple.clone();
        self.field.rules.retain(|rule| rule.key() != RULE_KEY);
        self.field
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
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, parent_ctx: &ClosureCtx<'_>) -> Html {
        let prepared = self.field.prepare(parent_ctx);
        let ctx = prepared.ctx();
        let multiple = self.multiple.get(&ctx);
        let policy = self.limits.resolve(&ctx);
        let current = ctx.get(&prepared.name);
        let entries = descriptor::entries(current, multiple, &policy);
        // 列表按合并视图渲染：登记后 `$field.append`、`remove`、`reorder` 才能从组件 state 里的已有文件起算。
        let array = matches!(current, Some(serde_json::Value::Array(_)));
        let visible = self.field.visible.get(&ctx);
        if array && visible {
            register_rendered(parent_ctx, &prepared.name, RenderedCollection::View);
        }
        let interactive = self.field.is_interactive(&ctx);
        let target = prepared.wire_target(&prepared.name);
        if self.direct && interactive && visible {
            register_direct_upload(parent_ctx, &target);
        }
        let list = self
            .view
            .list(&ctx, &prepared.name, multiple && array, interactive);
        let control = HtmlDiv::new()
            .class(ElementKind::FILE_UPLOAD.default_classes())
            .child(self.input(&prepared, &ctx, &policy, multiple, &target))
            .child(status::progress(&target, &ctx))
            .child(list.render(&ctx, &entries));
        prepared
            .wrap(control.to_html(), FieldChrome::Group, None)
            .style(crate::sdui::style!(file: "assets/fileupload.css"))
    }

    fn input(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        policy: &FilePolicy,
        multiple: bool,
        target: &str,
    ) -> Html {
        let mut input = HtmlInput::new()
            .with_attributes(
                prepared
                    .control_attributes()
                    .without("data-livecell-model")
                    .without("data-livecell-events")
                    .without("data-livecell-debounce")
                    // file input 的 value 是文件名，没有恢复价值；descriptor 已进 store。
                    .without("data-livecell-restore")
                    .without("data-livecell-bind")
                    // file input 不认 readonly，只读时同样禁用，否则仍能选文件上传。
                    .boolean("disabled", !self.field.is_interactive(ctx))
                    .data("livecell-upload", target),
            )
            .id(&prepared.name)
            .r#type("file")
            .name(&prepared.name);
        if let Some(accept) = self.accept_attribute(ctx, policy) {
            input = input.attr("accept", accept);
        }
        if self.direct {
            input = input.data("livecell-upload-direct", "");
        }
        if multiple {
            input = input.multiple();
            if self.append.get(ctx) {
                input = input.data("livecell-upload-mode", "append");
            }
        }
        input.to_html()
    }

    /// 显式声明的 accept 永远优先；只声明 `image()` 时补一条 image/* 作为选择器提示。
    fn accept_attribute(&self, ctx: &ClosureCtx<'_>, policy: &FilePolicy) -> Option<String> {
        match &self.accept {
            Some(accept) => Some(accept.get(ctx)),
            None => policy.images_only.then(|| "image/*".to_string()),
        }
    }
}

field_builders!(FileUpload);
