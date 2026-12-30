//! 上传状态。`kxedUploadStatus` 挂在 `.kxed-file-upload` 根上，接 runtime 在 window 上派发的 `kxed:upload.*` 事件，维护本次选中的文件、进度、失败原因与重试。
//! 上传结果由 runtime 写回字段：默认整体替换，追加模式经 `$field.append` 由服务端接在合并视图里的已有列表之后。

use crate::sdui::actions::Button;
use crate::sdui::directive::Directive;
use crate::sdui::fields::local_button_html;
use crate::sdui::{AttrBag, AttrBagExt, ClosureCtx, PreEscaped, RenderSink, Size, view};

pub(super) struct StatusConfig<'a> {
    pub(super) target: &'a str,
    /// 在浏览器里读出本次选中的图片，上传期间与上传成功后都用它显示。
    pub(super) local_preview: bool,
    pub(super) remove_label: &'a str,
}

pub(super) fn push_assets(sink: &mut RenderSink<'_>) {
    crate::sdui::bundles::push_sdui_components(sink);
    crate::sdui::bundles::push_upload(sink);
}

/// 根上的组件声明。入口的上传中、失败外观由样式按 `data-uploading`、`data-failed` 反查。
pub(super) fn root_attrs(config: &StatusConfig<'_>, ctx: &ClosureCtx<'_>) -> AttrBag {
    let mut options = serde_json::Map::new();
    options.insert("field".to_string(), config.target.into());
    if config.local_preview {
        options.insert("preview".to_string(), true.into());
    }
    let options = serde_json::Value::Object(options);
    let mut attrs = AttrBag::new()
        .attr("x-data", format!("kxedUploadStatus({options})"))
        .attr("x-bind:data-uploading", "uploading")
        .attr("x-bind:data-failed", "failed")
        .data("failed-label", ctx.sdui("sdui-upload-failed"))
        .data("too-large-label", ctx.sdui("sdui-file-too-large"))
        .data("unsupported-label", ctx.sdui("sdui-file-unsupported"))
        .data("too-many-label", ctx.sdui("sdui-file-too-many"))
        .data("started-label", ctx.sdui("sdui-upload-started"))
        .data("completed-label", ctx.sdui("sdui-upload-completed"));
    for event in ["selected", "started", "progress", "completed", "failed"] {
        attrs = attrs.attr(
            format!("x-on:kxed:upload-{event}.dot.window"),
            "receive($event)",
        );
    }
    attrs
}

/// 本次选中、还没写回字段的文件行：图标、文件名、大小与进度。上传成功后由服务端列表里的条目接替。
pub(super) fn render_pending_rows(sink: &mut RenderSink<'_>) {
    sink.render(view! {
        <ul class="kxed-file-list kxed-upload-pending">
            <template x-for="item in items" x-bind:key="item.id">
                <li class="kxed-file-item kxed-upload-pending-item">
                    <span class="kxed-file-icon" aria-hidden="true">{crate::sdui::icons::file_text()}</span>
                    <div class="kxed-file-info">
                        <span class="kxed-file-name" x-text="item.name"></span>
                        <span class="kxed-file-meta" x-text="item.size"></span>
                        <progress max="100" x-show="uploading" x-bind:value="progress" x-bind:aria-label="item.name"></progress>
                    </div>
                    <span class="kxed-file-meta" x-show="uploading" x-text="progress + '%'"></span>
                </li>
            </template>
        </ul>
    });
}

/// 图片方块里的进度。一个字段的一次上传只有一条总进度，各方块显示同一个数。`name` 是进度条可访问名的 Alpine 表达式。
pub(super) fn render_tile_progress(name: &'static str, sink: &mut RenderSink<'_>) {
    let progress = AttrBag::new()
        .attr("max", "100")
        .directive("x-bind:value", "progress")
        .directive("x-bind:aria-label", name);
    sink.render(view! {
        <div class="kxed-image-tile-progress" x-show="uploading" x-cloak="">
            <progress ..progress></progress>
            <span x-text="progress + '%'"></span>
        </div>
    });
}

/// 上传中的状态行。`data-kxed-pending` 让表单提交停下并把焦点带到这里；开始与完成由组件向读屏播报，这里不再设 live region。
pub(super) fn render_busy(ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let label = ctx.sdui("sdui-upload-started");
    sink.render(view! {
        <div class="kxed-upload-busy" tabindex="-1" x-show="uploading" x-cloak="" x-bind:data-kxed-pending="uploading">{label.as_str()}</div>
    });
}

/// 失败原因写成文字，后面跟重试与移除。重试只在浏览器还拿着那批文件时出现：格式、大小这类选中即被拒的失败，重试结果不会变。
pub(super) fn render_error(
    config: &StatusConfig<'_>,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let failed_label = ctx.sdui("sdui-upload-failed");
    let button = |label: String| Button::make(label).subtle().size(Size::CompactXs);
    let retry = local_button_html(
        button(ctx.sdui("sdui-upload-retry")),
        "retry()",
        &[("x-show", "retryable")],
    );
    let dismiss = local_button_html(button(config.remove_label.to_string()), "dismiss()", &[]);
    sink.render(view! {
        <div class="kxed-upload-error" x-show="failed" x-cloak="">
            <span x-text="errorMessage">{failed_label.as_str()}</span>
            {PreEscaped(retry.as_str())}
            {PreEscaped(dismiss.as_str())}
        </div>
    });
}
