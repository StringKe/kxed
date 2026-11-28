//! 上传进度条。上传结果由 runtime 写回字段：默认整体替换，追加模式经 `$field.append` 由服务端接在合并视图里的已有列表之后。

use crate::sdui::{ClosureCtx, Html, HtmlDiv, HtmlProgress, HtmlSpan, ToHtml};

pub(super) fn progress(target: &str, ctx: &ClosureCtx<'_>) -> Html {
    let options = serde_json::json!({ "field": target });
    HtmlDiv::new()
        .class("kxed-upload-progress")
        .attr("x-data", format!("kxedUploadStatus({options})"))
        .attr("x-show", "uploading || failed")
        .attr("x-cloak", "")
        .attr("x-bind:data-failed", "failed")
        .attr("x-on:kxed:upload-started.dot.window", "receive($event)")
        .attr("x-on:kxed:upload-progress.dot.window", "receive($event)")
        .attr("x-on:kxed:upload-completed.dot.window", "receive($event)")
        .attr("x-on:kxed:upload-failed.dot.window", "receive($event)")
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
                .role("alert")
                .child(Html::text(&ctx.sdui("sdui-upload-failed"))),
        )
        .to_html()
}
