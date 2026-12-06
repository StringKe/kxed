//! 上传进度条与本地实时图片预览。上传结果由 runtime 写回字段：默认整体替换，追加模式经 `$field.append` 由服务端接在合并视图里的已有列表之后。

use crate::sdui::{
    ClosureCtx, Html, HtmlButton, HtmlDiv, HtmlImg, HtmlLi, HtmlProgress, HtmlSpan, HtmlTemplate,
    HtmlUl, ToHtml,
};

pub(super) struct StatusConfig<'a> {
    pub(super) target: &'a str,
    pub(super) local_preview: bool,
    pub(super) remove_label: &'a str,
    pub(super) aspect_ratio: Option<&'a str>,
}

pub(super) fn progress(config: &StatusConfig<'_>, ctx: &ClosureCtx<'_>) -> Html {
    let failed_label = ctx.sdui("sdui-upload-failed");
    let options = serde_json::json!({ "field": config.target });
    let mut root = HtmlDiv::new()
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
        root = root.attr("x-on:kxed:upload-preview.dot.window", "receive($event)");
    }
    let bar = HtmlDiv::new()
        .class("kxed-upload-progress")
        .attr("x-show", "uploading || failed")
        .attr("x-cloak", "")
        .attr("x-bind:data-failed", "failed")
        .role("status")
        .child(
            HtmlProgress::new()
                .max("100")
                .attr("x-show", "uploading")
                .attr("x-bind:value", "progress"),
        )
        .child(
            HtmlSpan::new()
                .attr("x-show", "uploading")
                .attr("x-text", "progress + '%'"),
        )
        .child(
            HtmlSpan::new()
                .class("kxed-upload-error")
                .attr("x-show", "failed")
                .attr("x-text", "errorMessage")
                .role("alert")
                .child(Html::text(&failed_label)),
        );
    root = root.child(bar);
    if config.local_preview {
        root = root.child(local_preview_list(config.remove_label, config.aspect_ratio));
    }
    root.to_html()
}

fn local_preview_list(remove_label: &str, aspect_ratio: Option<&str>) -> Html {
    let mut img = HtmlImg::new()
        .class("kxed-file-preview kxed-upload-local-thumb")
        .attr("x-bind:src", "item.url")
        .attr("x-bind:alt", "item.name");
    if let Some(ratio) = aspect_ratio.filter(|r| !r.is_empty()) {
        img = img.data("aspect-ratio", ratio);
    }
    let item = HtmlLi::new()
        .class("kxed-file-item kxed-upload-local-preview")
        .child(img)
        .child(
            HtmlDiv::new().class("kxed-file-info").child(
                HtmlSpan::new()
                    .class("kxed-file-name")
                    .attr("x-text", "item.name"),
            ),
        )
        .child(
            HtmlDiv::new().class("kxed-file-actions").child(
                HtmlButton::new()
                    .r#type("button")
                    .class("kxed-file-action kxed-file-delete")
                    .aria("label", remove_label)
                    .attr("x-on:click", "removePreview(item.id)")
                    .child(Html::text(remove_label)),
            ),
        );
    HtmlUl::new()
        .class("kxed-file-list kxed-file-list-grid kxed-upload-local-previews")
        .attr("x-show", "hasPreviews")
        .attr("x-cloak", "")
        .child(
            HtmlTemplate::new()
                .attr("x-for", "item in previews")
                .attr("x-bind:key", "item.id")
                .child(item),
        )
        .to_html()
}
