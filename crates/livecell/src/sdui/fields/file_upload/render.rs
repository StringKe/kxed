//! `FileUpload` 与 `ImageUpload` 共用的 DOM 渲染实现。

use super::{
    descriptor::{self, FilePolicy},
    status::{self, StatusConfig},
    ImageHints, UploadCore,
};
use crate::sdui::schema::{
    field::{Field, FieldChrome},
    nested::{register_direct_upload, register_rendered},
    Closure, ClosureCtx, ElementKind, PreparedField,
};
use crate::sdui::store::rendered::RenderedCollection;
use crate::sdui::{Html, HtmlDiv, HtmlInput, HtmlSpan, ToHtml};

pub(super) fn render_upload(
    field: &Field,
    core: &UploadCore,
    hints: Option<ImageHints>,
    parent_ctx: &ClosureCtx<'_>,
) -> Html {
    let prepared = field.prepare(parent_ctx);
    let ctx = prepared.ctx();
    let multiple = core.multiple.get(&ctx);
    let policy = core.limits.resolve(&ctx);
    let current = ctx.get(&prepared.name);
    let entries = descriptor::entries(current, multiple, &policy);
    // 列表按合并视图渲染：登记后 `$field.append`、`remove`、`reorder` 才能从组件 state 里的已有文件起算。
    let array = matches!(current, Some(serde_json::Value::Array(_)));
    let visible = field.visible.get(&ctx);
    if array && visible {
        register_rendered(parent_ctx, &prepared.name, RenderedCollection::View);
    }
    let interactive = field.is_interactive(&ctx);
    let target = prepared.wire_target(&prepared.name);
    if core.direct && core.presign_url.is_none() && interactive && visible {
        register_direct_upload(parent_ctx, &target);
    }
    let aspect_ratio = hints.as_ref().and_then(|h| h.aspect_ratio.clone());
    let list = core.view.list(
        &ctx,
        &prepared.name,
        multiple && array,
        interactive,
        aspect_ratio.clone(),
    );
    let delete_label = core.view.delete_label.get(&ctx);
    let status_config = StatusConfig {
        target: &target,
        local_preview: core.local_preview,
        remove_label: &delete_label,
        aspect_ratio: aspect_ratio.as_deref(),
    };
    let mut control = HtmlDiv::new()
        .class(ElementKind::FILE_UPLOAD.default_classes())
        .child(render_input(
            field,
            core,
            &prepared,
            &ctx,
            &policy,
            multiple,
            entries.len(),
            &target,
        ));
    if let Some(hints) = hints.as_ref() {
        if let Some(bar) = render_image_hints(hints) {
            control = control.child(bar);
        }
    }
    control = control
        .child(status::progress(&status_config, &ctx))
        .child(list.render(&ctx, &entries));
    prepared
        .wrap(control.to_html(), FieldChrome::Group, None)
        .style(crate::sdui::style!(file: "assets/fileupload.css"))
}

fn render_image_hints(hints: &ImageHints) -> Option<Html> {
    let mut items = Vec::new();
    if let Some(ratio) = hints.aspect_ratio.as_deref().filter(|r| !r.is_empty()) {
        items.push(
            HtmlSpan::new()
                .class("kxed-image-upload-hint")
                .data("hint-kind", "aspect-ratio")
                .child(Html::text(ratio))
                .to_html(),
        );
    }
    if let Some(dim) = hints.dimensions_hint.as_deref().filter(|d| !d.is_empty()) {
        items.push(
            HtmlSpan::new()
                .class("kxed-image-upload-hint")
                .data("hint-kind", "dimensions")
                .child(Html::text(dim))
                .to_html(),
        );
    }
    if items.is_empty() {
        return None;
    }
    Some(
        HtmlDiv::new()
            .class("kxed-image-upload-hints")
            .children(items)
            .to_html(),
    )
}

#[allow(clippy::too_many_arguments)]
fn render_input(
    field: &Field,
    core: &UploadCore,
    prepared: &PreparedField<'_>,
    ctx: &ClosureCtx<'_>,
    policy: &FilePolicy,
    multiple: bool,
    existing_count: usize,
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
                .boolean("disabled", !field.is_interactive(ctx))
                .data("livecell-upload", target),
        )
        .id(&prepared.name)
        .r#type("file")
        .name(&prepared.name);
    if let Some(accept) = accept_attribute(policy) {
        input = input.attr("accept", accept);
    }
    if let Some(max_bytes) = policy.max_bytes {
        input = input.data("livecell-upload-max-bytes", max_bytes.to_string());
    }
    if let Some(max_files) = policy.max_files {
        input = input.data("livecell-upload-max-files", max_files.to_string());
        if multiple && core.append.get(ctx) {
            input = input.data("livecell-upload-existing", existing_count.to_string());
        }
    }
    if let Some(url) = safe_endpoint(core.upload_url.as_ref(), ctx) {
        input = input.data("livecell-upload-url", url);
    }
    if core.direct {
        input = input.data("livecell-upload-direct", "");
    }
    if let Some(url) = safe_endpoint(core.presign_url.as_ref(), ctx) {
        input = input.data("livecell-upload-presign-url", url);
    }
    if core.local_preview {
        input = input.data("livecell-upload-preview", "");
    }
    if multiple {
        input = input.multiple();
        if core.append.get(ctx) {
            input = input.data("livecell-upload-mode", "append");
        }
    }
    input.to_html()
}

fn safe_endpoint(endpoint: Option<&Closure<String>>, ctx: &ClosureCtx<'_>) -> Option<String> {
    endpoint
        .map(|url| url.get(ctx))
        .filter(|url| !url.is_empty() && crate::sdui::url::is_safe_href(url))
}

/// 显式声明的 accept 永远优先；只声明 `image()` 时补一条 image/* 作为选择器提示。
fn accept_attribute(policy: &FilePolicy) -> Option<String> {
    if !policy.accepted_types.is_empty() {
        return Some(policy.accepted_types.join(","));
    }
    policy.images_only.then(|| "image/*".to_string())
}
