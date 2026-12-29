//! `FileUpload` 与 `ImageUpload` 共用的 DOM 渲染实现。入口有三种：图片字段是图片墙，普通文件字段默认是按钮加文件行，声明 `dropzone()` 后是整块拖放区。

use super::{
    ImageHints, UploadCore,
    descriptor::{self, FilePolicy},
    dropzone,
    status::{self, StatusConfig},
    wall::Wall,
};
use crate::sdui::actions::Button;
use crate::sdui::fields::local_button_html;
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, PreparedField, Size,
    field::{Field, FieldChrome},
    nested::{register_direct_upload, register_rendered, register_upload_context},
    shape::Leaf,
};
use crate::sdui::store::rendered::RenderedCollection;
use crate::sdui::{
    AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr, icons, push_style, view,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    Button,
    Dropzone,
    Wall,
}

impl Entry {
    fn name(self) -> &'static str {
        match self {
            Self::Button => "button",
            Self::Dropzone => "dropzone",
            Self::Wall => "wall",
        }
    }
}

pub(super) fn render_upload(
    field: &Field,
    core: &UploadCore,
    hints: Option<ImageHints>,
    parent_ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let prepared = field.prepare(parent_ctx).shaped(Leaf::Media);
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
    if interactive && visible {
        register_upload_context(&ctx, &target, &core.context);
    }
    let entry = if policy.images_only {
        Entry::Wall
    } else if core.dropzone {
        Entry::Dropzone
    } else {
        Entry::Button
    };
    let wall = entry == Entry::Wall;
    let size = field.size.get(&ctx);
    let aspect_ratio = hints.as_ref().and_then(|h| h.aspect_ratio.clone());
    // 方块上的图标键用小一档，两枚并排也放得进最窄的方块。
    let list_size = if wall { Size::Xs } else { size };
    let list = core.view.list(
        &ctx,
        &prepared.name,
        multiple && array,
        interactive,
        aspect_ratio,
        list_size,
    );
    // 追加模式到了数量上限就不再接文件；整体替换的字段重新选一批，不受已有数量限制。
    let full = multiple
        && core.append.get(&ctx)
        && policy.max_files.is_some_and(|max| entries.len() >= max);
    let pickable = interactive && !full;
    let status_config = StatusConfig {
        target: &target,
        local_preview: wall && core.local_preview,
        remove_label: &list.labels.delete.text,
    };
    let mut root_attrs = prepared
        .labelled(status::root_attrs(&status_config, &ctx))
        .class(ElementKind::FILE_UPLOAD.default_classes())
        .role("group")
        .data("upload-entry", entry.name())
        .boolean("data-single", !multiple)
        .boolean("data-filled", !entries.is_empty());
    if core.view.avatar {
        root_attrs = root_attrs.class(ElementKind::FILE_AVATAR.default_classes());
    }
    let ctx_ref = &ctx;
    let policy_ref = &policy;
    let hints_ref = hints.as_ref();
    let status_config_ref = &status_config;
    let list_ref = &list;
    let entries_ref = entries.as_slice();
    let replace = !multiple && !entries.is_empty();
    let input = InputConfig {
        core,
        prepared: &prepared,
        policy: policy_ref,
        multiple,
        existing_count: entries.len(),
        target: target.as_str(),
        disabled: !pickable,
        // 按钮和图片墙由真正的按钮打开选择框，file input 整个藏起来；拖放区的 input 留着接键盘焦点。
        hidden: entry != Entry::Dropzone,
    };
    let input_ref = &input;
    let wall_config = Wall {
        multiple,
        pickable,
        local_preview: status_config.local_preview,
        policy: policy_ref,
        hints: hints_ref,
    };
    let wall_ref = &wall_config;
    let pick = (entry == Entry::Button).then(|| {
        let button = Button::make(ctx.sdui("sdui-upload-pick"))
            .variant_default()
            .icon(icons::upload())
            .size(size.regular())
            .disabled_if(!pickable);
        // 上传中不接新的选择；本来就禁用的按钮不挂这条绑定，否则会被它重新启用。
        let busy: &[(&str, &str)] = if pickable {
            &[("x-bind:disabled", "uploading")]
        } else {
            &[]
        };
        local_button_html(button, "pick()", busy)
    });
    let pick_ref = pick.as_deref();
    let control = view! {
        <div ..root_attrs>
            @match entry {
                Entry::Wall => {
                    {Lazy::new(|s2: &mut RenderSink<'_>| {
                        render_input(input_ref, ctx_ref, s2);
                        list_ref.render_wall(ctx_ref, entries_ref, wall_ref, s2);
                    })}
                },
                // 整块是包住 file input 的 label，点哪里都打开选择框，Tab 落在藏起来的 input 上。两枚图标按拖拽状态由样式切换。
                Entry::Dropzone => {
                    <label class="kxed-file-dropzone">
                        {Lazy::new(|s2: &mut RenderSink<'_>| render_input(input_ref, ctx_ref, s2))}
                        <span class="kxed-file-dropzone-icon" data-dropzone-icon="idle" aria-hidden="true">{icons::upload()}</span>
                        <span class="kxed-file-dropzone-icon" data-dropzone-icon="reject" aria-hidden="true">{icons::x()}</span>
                        {Lazy::new(|s2: &mut RenderSink<'_>| {
                            dropzone::render_title(ctx_ref, replace, s2);
                            dropzone::render_hint(ctx_ref, policy_ref, hints_ref, multiple, s2);
                        })}
                    </label>
                },
                Entry::Button => {
                    <div class="kxed-file-trigger">
                        {Lazy::new(|s2: &mut RenderSink<'_>| render_input(input_ref, ctx_ref, s2))}
                        {PreEscaped(pick_ref.unwrap_or_default())}
                        {Lazy::new(|s2: &mut RenderSink<'_>| {
                            dropzone::render_hint(ctx_ref, policy_ref, hints_ref, multiple, s2);
                        })}
                    </div>
                },
            }
            {Lazy::new(|s2: &mut RenderSink<'_>| {
                if !wall {
                    list_ref.render(ctx_ref, entries_ref, s2);
                    if pickable {
                        status::render_pending_rows(s2);
                    }
                }
                if pickable {
                    status::render_error(status_config_ref, ctx_ref, s2);
                }
                // 跟着 interactive 而不是 pickable：追加到数量上限后这次完成仍要播报。
                if interactive {
                    status::render_announcer(s2);
                }
            })}
        </div>
    };
    prepared.wrap_control(
        FieldChrome::Group,
        |s| {
            push_style(s, crate::sdui::style!(file: "assets/fileupload.css"));
            if wall {
                push_style(s, crate::sdui::style!(file: "assets/imagewall.css"));
            }
            status::push_assets(s);
            control.render_to(s);
        },
        sink,
    );
}

struct InputConfig<'a> {
    core: &'a UploadCore,
    prepared: &'a PreparedField<'a>,
    policy: &'a FilePolicy,
    multiple: bool,
    existing_count: usize,
    target: &'a str,
    disabled: bool,
    hidden: bool,
}

fn render_input(config: &InputConfig<'_>, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let InputConfig {
        core,
        prepared,
        policy,
        multiple,
        existing_count,
        target,
        disabled,
        hidden,
    } = *config;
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
        .boolean("disabled", disabled)
        .boolean("hidden", hidden)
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
