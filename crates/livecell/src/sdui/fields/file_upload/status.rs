//! 上传进度条与本地实时图片预览。上传结果由 runtime 写回字段：默认整体替换，追加模式经 `$field.append` 由服务端接在合并视图里的已有列表之后。

use crate::sdui::{write_el, write_void_el, AttrBag, AttrBagExt, ClosureCtx, RenderSink};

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
    let bar_attrs = AttrBag::new()
        .class("kxed-upload-progress")
        .attr("x-show", "uploading || failed")
        .attr("x-cloak", "")
        .attr("x-bind:data-failed", "failed")
        .role("status");
    let progress_attrs = AttrBag::new()
        .attr("max", "100")
        .attr("x-show", "uploading")
        .attr("x-bind:value", "progress");
    let pct_attrs = AttrBag::new()
        .attr("x-show", "uploading")
        .attr("x-text", "progress + '%'");
    let err_attrs = AttrBag::new()
        .class("kxed-upload-error")
        .attr("x-show", "failed")
        .attr("x-text", "errorMessage")
        .role("alert");
    write_el(sink, "div", &root_attrs, |s| {
        write_el(s, "div", &bar_attrs, |s2| {
            write_el(s2, "progress", &progress_attrs, |_| {});
            write_el(s2, "span", &pct_attrs, |_| {});
            write_el(s2, "span", &err_attrs, |s3| s3.buf.push_escaped(&failed_label));
        });
        if config.local_preview {
            render_local_preview_list(config.remove_label, config.aspect_ratio, s);
        }
    });
}

fn render_local_preview_list(
    remove_label: &str,
    aspect_ratio: Option<&str>,
    sink: &mut RenderSink<'_>,
) {
    let mut img_attrs = AttrBag::new()
        .class("kxed-file-preview kxed-upload-local-thumb")
        .attr("x-bind:src", "item.url")
        .attr("x-bind:alt", "item.name");
    if let Some(ratio) = aspect_ratio.filter(|r| !r.is_empty()) {
        img_attrs = img_attrs.data("aspect-ratio", ratio);
    }
    let ul_attrs = AttrBag::new()
        .class("kxed-file-list kxed-file-list-grid kxed-upload-local-previews")
        .attr("x-show", "hasPreviews")
        .attr("x-cloak", "");
    let tpl_attrs = AttrBag::new()
        .attr("x-for", "item in previews")
        .attr("x-bind:key", "item.id");
    let li_attrs = AttrBag::new().class("kxed-file-item kxed-upload-local-preview");
    let info_attrs = AttrBag::new().class("kxed-file-info");
    let name_attrs = AttrBag::new()
        .class("kxed-file-name")
        .attr("x-text", "item.name");
    let actions_attrs = AttrBag::new().class("kxed-file-actions");
    let btn_attrs = AttrBag::new()
        .attr("type", "button")
        .class("kxed-file-action kxed-file-delete")
        .aria("label", remove_label)
        .attr("x-on:click", "removePreview(item.id)");
    write_el(sink, "ul", &ul_attrs, |s| {
        write_el(s, "template", &tpl_attrs, |s2| {
            write_el(s2, "li", &li_attrs, |s3| {
                write_void_el(s3.buf, "img", &img_attrs);
                write_el(s3, "div", &info_attrs, |s4| {
                    write_el(s4, "span", &name_attrs, |_| {});
                });
                write_el(s3, "div", &actions_attrs, |s4| {
                    write_el(s4, "button", &btn_attrs, |s5| s5.buf.push_escaped(remove_label));
                });
            });
        });
    });
}
