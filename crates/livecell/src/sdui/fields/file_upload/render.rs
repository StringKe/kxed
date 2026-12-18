//! `FileUpload` 与 `ImageUpload` 共用的 DOM 渲染实现。

use super::{
    descriptor::{self, FilePolicy},
    status::{self, StatusConfig},
    ImageHints, UploadCore,
};
use crate::sdui::schema::{
    field::{Field, FieldChrome},
    nested::{register_direct_upload, register_rendered, register_upload_context},
    Closure, ClosureCtx, ElementKind, PreparedField,
};
use crate::sdui::store::rendered::RenderedCollection;
use crate::sdui::{push_style, view, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr};

pub(super) fn render_upload(
    field: &Field,
    core: &UploadCore,
    hints: Option<ImageHints>,
    parent_ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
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
    if interactive && visible && !core.context.is_empty() {
        let mut metadata = std::collections::BTreeMap::new();
        for (key, value) in &core.context {
            let k = key.get(&ctx);
            if !k.is_empty() {
                metadata.insert(k, value.get(&ctx));
            }
        }
        if !metadata.is_empty() {
            register_upload_context(parent_ctx, &target, metadata);
        }
    }
    let size = field.size.get(&ctx);
    let aspect_ratio = hints.as_ref().and_then(|h| h.aspect_ratio.clone());
    let list = core.view.list(
        &ctx,
        &prepared.name,
        multiple && array,
        interactive,
        aspect_ratio.clone(),
        size,
    );
    let delete_label = core.view.delete_label.get(&ctx);
    let status_config = StatusConfig {
        target: &target,
        local_preview: core.local_preview,
        remove_label: &delete_label,
        aspect_ratio: aspect_ratio.as_deref(),
        size,
    };
    let root_class = ElementKind::FILE_UPLOAD.default_classes();
    let prepared_ref = &prepared;
    let ctx_ref = &ctx;
    let policy_ref = &policy;
    let target_ref = target.as_str();
    let hints_ref = hints.as_ref();
    let status_config_ref = &status_config;
    let list_ref = &list;
    let entries_ref = entries.as_slice();
    // 拖放区是 Mantine Dropzone 的形状：虚线框里图标、file input 与尺寸提示同一行。file input 撑满剩余宽度，拖放与点击都直接落在原生控件上，不另写拖放脚本；
    // 选择按钮藏起来，只留浏览器自带的「未选择任何文件」状态文字。
    let control = view! {
        <div class=root_class>
            <div class="kxed-file-dropzone">
                <span class="kxed-file-dropzone-icon" aria-hidden="true">{crate::sdui::icons::upload()}</span>
                {Lazy::new(|s2: &mut RenderSink<'_>| {
                    render_input(
                        field,
                        core,
                        prepared_ref,
                        ctx_ref,
                        policy_ref,
                        multiple,
                        entries_ref.len(),
                        target_ref,
                        s2,
                    );
                })}
                @match hints_ref {
                    Some(hints) => {
                        {Lazy::new(|s2: &mut RenderSink<'_>| render_image_hints(hints, s2))}
                    },
                    None => {},
                }
            </div>
            {Lazy::new(|s2: &mut RenderSink<'_>| {
                status::render_progress(status_config_ref, ctx_ref, s2);
                list_ref.render(ctx_ref, entries_ref, s2);
            })}
        </div>
    };
    prepared.wrap_control(
        FieldChrome::Group,
        |s| {
            push_style(s, crate::sdui::style!(file: "assets/fileupload.css"));
            control.render_to(s);
        },
        sink,
    );
}

fn render_image_hints(hints: &ImageHints, sink: &mut RenderSink<'_>) {
    let ratio = hints.aspect_ratio.as_deref().filter(|r| !r.is_empty());
    let dim = hints.dimensions_hint.as_deref().filter(|d| !d.is_empty());
    if ratio.is_none() && dim.is_none() {
        return;
    }
    sink.render(view! {
        <div class="kxed-image-upload-hints">
            @match ratio {
                Some(ratio) => {
                    <span class="kxed-image-upload-hint" data-hint-kind="aspect-ratio">{ratio}</span>
                },
                None => {},
            }
            @match dim {
                Some(dim) => {
                    <span class="kxed-image-upload-hint" data-hint-kind="dimensions">{dim}</span>
                },
                None => {},
            }
        </div>
    });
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
    sink: &mut RenderSink<'_>,
) {
    // file input 的 value 是文件名，没有恢复价值；descriptor 已进 store。
    const STRIPPED: &[&str] = &[
        "data-livecell-model",
        "data-livecell-events",
        "data-livecell-debounce",
        "data-livecell-restore",
        "data-livecell-bind",
    ];
    let mut attrs = AttrBag::new();
    for (k, v) in prepared.control_attributes().entries() {
        if STRIPPED.contains(&k.as_str()) {
            continue;
        }
        match v {
            Some(val) => attrs = attrs.attr(k.clone(), val.clone()),
            None => attrs = attrs.bool_attr(k.clone(), true),
        }
    }
    // file input 不认 readonly，只读时同样禁用，否则仍能选文件上传。
    attrs = attrs
        .boolean("disabled", !field.is_interactive(ctx))
        .data("livecell-upload", target)
        .id(&prepared.name)
        .attr("type", "file")
        .name(&prepared.name);
    if let Some(accept) = accept_attribute(policy) {
        attrs = attrs.attr("accept", accept);
    }
    if let Some(max_bytes) = policy.max_bytes {
        attrs = attrs.data("livecell-upload-max-bytes", max_bytes.to_string());
    }
    if let Some(max_files) = policy.max_files {
        attrs = attrs.data("livecell-upload-max-files", max_files.to_string());
        if multiple && core.append.get(ctx) {
            attrs = attrs.data("livecell-upload-existing", existing_count.to_string());
        }
    }
    if let Some(url) = safe_endpoint(core.upload_url.as_ref(), ctx) {
        attrs = attrs.data("livecell-upload-url", url);
    }
    if core.direct {
        attrs = attrs.data("livecell-upload-direct", "");
    }
    if let Some(url) = safe_endpoint(core.presign_url.as_ref(), ctx) {
        attrs = attrs.data("livecell-upload-presign-url", url);
    }
    if core.local_preview {
        attrs = attrs.data("livecell-upload-preview", "");
    }
    if multiple {
        attrs = attrs.boolean("multiple", true);
        if core.append.get(ctx) {
            attrs = attrs.data("livecell-upload-mode", "append");
        }
    }
    sink.render(view! { <input ..attrs> });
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
