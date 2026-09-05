//! 上传进度条与追加模式的合流桥。默认模式下 runtime 直接把结果写进字段路径；
//! 追加模式先写进 `<name>:incoming` 暂存位，再由这里的 Alpine 表达式把已有值与本批结果
//! 拼好整体回写，因为 runtime 的 upload 通道只会整体替换目标路径。

use crate::{Html, HtmlDiv, HtmlProgress, HtmlSpan, ToHtml};

pub(super) fn progress(target: &str, append: Option<&str>) -> Html {
    let target_json = serde_json::to_string(target).expect("upload target serializes");
    let mut completed =
        format!("if ($event.detail.field === {target_json}) {{ progress=100; uploading=false; failed=false }}");
    if let Some(path) = append {
        completed.push_str("; ");
        completed.push_str(&merge(&target_json, path));
    }
    HtmlDiv::new()
        .class("kxed-upload-progress")
        .attr("x-data", "{uploading:false,failed:false,progress:0}")
        .attr("x-show", "uploading || failed")
        .attr("x-cloak", "")
        .attr("x-bind:data-failed", "failed")
        .attr("x-on:kxed:upload-started.dot.window", format!("if ($event.detail.field === {target_json}) {{ uploading=true; failed=false; progress=0 }}"))
        .attr("x-on:kxed:upload-progress.dot.window", format!("if ($event.detail.field === {target_json}) progress=$event.detail.percent"))
        .attr("x-on:kxed:upload-completed.dot.window", completed)
        .attr("x-on:kxed:upload-failed.dot.window", format!("if ($event.detail.field === {target_json}) {{ uploading=false; failed=true }}"))
        .role("status")
        .child(HtmlProgress::new().max("100").attr("x-show", "uploading").attr("x-bind:value", "progress"))
        .child(HtmlSpan::new().attr("x-show", "uploading").attr("x-text", "progress + '%'"))
        .child(HtmlSpan::new().class("kxed-upload-error").attr("x-show", "failed").role("alert").child(Html::text("Upload failed")))
        .to_html()
}

/// 表达式里的字段路径全部由服务端 JSON 编码后写入，绝不拼接使用者输入。
fn merge(target_json: &str, path: &str) -> String {
    let read = serde_json::to_string(path).expect("upload path serializes");
    let write = serde_json::to_string(&format!("field:{path}")).expect("upload path serializes");
    format!(
        "if ($event.detail.field === {target_json}) window.$kxed.request.batch({{updates:[{{path:{write},value:(Array.isArray($get({read}))?$get({read}):[]).concat($event.detail.files)}}]}}).catch(function(){{}})"
    )
}
