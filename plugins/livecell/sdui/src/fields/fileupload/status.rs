//! 上传进度条。上传结果由 runtime 写回字段：默认整体替换，追加模式经 `$field.append`
//! 由服务端接在合并视图里的已有列表之后。

use crate::{Html, HtmlDiv, HtmlProgress, HtmlSpan, ToHtml};

pub(super) fn progress(target: &str) -> Html {
    let target_json = serde_json::to_string(target).expect("upload target serializes");
    HtmlDiv::new()
        .class("kxed-upload-progress")
        .attr("x-data", "{uploading:false,failed:false,progress:0}")
        .attr("x-show", "uploading || failed")
        .attr("x-cloak", "")
        .attr("x-bind:data-failed", "failed")
        .attr("x-on:kxed:upload-started.dot.window", format!("if ($event.detail.field === {target_json}) {{ uploading=true; failed=false; progress=0 }}"))
        .attr("x-on:kxed:upload-progress.dot.window", format!("if ($event.detail.field === {target_json}) progress=$event.detail.percent"))
        .attr("x-on:kxed:upload-completed.dot.window", format!("if ($event.detail.field === {target_json}) {{ progress=100; uploading=false; failed=false }}"))
        .attr("x-on:kxed:upload-failed.dot.window", format!("if ($event.detail.field === {target_json}) {{ uploading=false; failed=true }}"))
        .role("status")
        .child(HtmlProgress::new().max("100").attr("x-show", "uploading").attr("x-bind:value", "progress"))
        .child(HtmlSpan::new().attr("x-show", "uploading").attr("x-text", "progress + '%'"))
        .child(HtmlSpan::new().class("kxed-upload-error").attr("x-show", "failed").role("alert").child(Html::text("Upload failed")))
        .to_html()
}
