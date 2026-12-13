//! 上传进度条与本地实时图片预览。上传结果由 runtime 写回字段：默认整体替换，追加模式经 `$field.append` 由服务端接在合并视图里的已有列表之后。

use crate::sdui::{view, AttrBag, AttrBagExt, ClosureCtx, Lazy, RenderSink};

pub(super) struct StatusConfig<'a> {
    pub(super) target: &'a str,
    pub(super) local_preview: bool,
    pub(super) remove_label: &'a str,
    pub(super) aspect_ratio: Option<&'a str>,
}

pub(super) fn render_progress(
    config: &StatusConfig<'_>,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    crate::sdui::bundles::push_sdui_components(sink);
    crate::sdui::bundles::push_upload(sink);
    let failed_label = ctx.sdui("sdui-upload-failed");
    let options = serde_json::json!({ "field": config.target });
    let mut root_attrs = AttrBag::new()
        .class("kxed-upload-status")
        .attr("x-data", format!("kxedUploadStatus({options})"))
        .data("failed-label", &failed_label)
        .data("too-large-label", ctx.sdui("sdui-file-too-large"))
        .data("unsupported-label", ctx.sdui("sdui-file-unsupported"))
        .data("too-many-label", ctx.sdui("sdui-file-too-many"))
        .attr("x-on:kxed:upload-started.dot.window", "receive($event)")
        .attr("x-on:kxed:upload-progress.dot.window", "receive($event)")
        .attr("x-on:kxed:upload-completed.dot.window", "receive($event)")
        .attr("x-on:kxed:upload-failed.dot.window", "receive($event)");
    if config.local_preview {
        root_attrs = root_attrs.attr("x-on:kxed:upload-preview.dot.window", "receive($event)");
    }
    let failed_label_ref = failed_label.as_str();
    sink.render(view! {
        <div ..root_attrs>
            <div
                class="kxed-upload-progress"
                x-show="uploading || failed"
                x-cloak=""
                x-bind:data-failed="failed"
                role="status"
            >
                <progress max="100" x-show="uploading" x-bind:value="progress"></progress>
                <span x-show="uploading" x-text="progress + '%'"></span>
                <span class="kxed-upload-error" x-show="failed" x-text="errorMessage" role="alert">
                    {failed_label_ref}
                </span>
            </div>
            @if config.local_preview {
                {Lazy::new(|s: &mut RenderSink<'_>| {
                    render_local_preview_list(config.remove_label, config.aspect_ratio, s);
                })}
            }
        </div>
    });
}

fn render_local_preview_list(
    remove_label: &str,
    aspect_ratio: Option<&str>,
    sink: &mut RenderSink<'_>,
) {
    let ratio = aspect_ratio.filter(|r| !r.is_empty());
    sink.render(view! {
        <ul
            class="kxed-file-list kxed-file-list-grid kxed-upload-local-previews"
            x-show="hasPreviews"
            x-cloak=""
        >
            <template x-for="item in previews" x-bind:key="item.id">
                <li class="kxed-file-item kxed-upload-local-preview">
                    <img
                        class="kxed-file-preview kxed-upload-local-thumb"
                        x-bind:src="item.url"
                        x-bind:alt="item.name"
                        data-aspect-ratio=ratio
                    >
                    <div class="kxed-file-info">
                        <span class="kxed-file-name" x-text="item.name"></span>
                    </div>
                    <div class="kxed-file-actions">
                        <button
                            type="button"
                            class="kxed-file-action kxed-file-delete"
                            aria-label=remove_label
                            x-on:click="removePreview(item.id)"
                        >
                            {remove_label}
                        </button>
                    </div>
                </li>
            </template>
        </ul>
    });
}
