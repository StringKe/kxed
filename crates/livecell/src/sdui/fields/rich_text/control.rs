//! 值载体与交给编辑器的配置。wire 契约全部在 hidden input 上：runtime 读值与恢复表单态只认 input、select、textarea。
//! 可编辑元素由脚本建在挂载元素里，服务端渲染不到，它的 class 与 aria 因此经根元素的 `data-*` 转交。

use super::rule::Policy;
use crate::sdui::fields::pin_input::carrier::without_attrs;
use crate::sdui::rich_text::RichTextRules;
use crate::sdui::schema::{ClosureCtx, PreparedField};
use crate::sdui::{view, AttrBag, AttrBagExt, RenderSink};
use serde_json::{json, Map, Value};

/// 承载字段值的 hidden input，`value` 是文档 JSON 的文本，空串即 `null`。
pub(super) fn render_value_input(
    prepared: &PreparedField<'_>,
    control: &AttrBag,
    value: &str,
    sink: &mut RenderSink<'_>,
) {
    let attrs = AttrBag::new()
        .id(format!("{}-value", prepared.name))
        .merge(&without_attrs(
            control,
            &["class", "placeholder", "autofocus"],
        ))
        .name(&prepared.name)
        .attr("type", "hidden")
        .attr("value", value)
        .data("livecell-value", "json")
        .attr("x-ref", "value")
        .attr("x-on:input", "adopt()");
    sink.render(view! { <input ..attrs> });
}

/// 编辑器配置，任何一项变化都会让浏览器重建编辑器；锁定与 aria 会随渲染变化，不放在这里。
pub(super) fn config(
    prepared: &PreparedField<'_>,
    control: &AttrBag,
    policy: &Policy,
    ctx: &ClosureCtx<'_>,
) -> String {
    let tools: Vec<&str> = policy
        .tools(ctx)
        .into_iter()
        .map(|tool| tool.slug())
        .collect();
    let mut config = json!({
        "name": prepared.name,
        "target": prepared.wire_target(&prepared.name),
        "tools": tools,
        "protocols": policy.protocols,
        "maxDepth": RichTextRules::MAX_DEPTH,
        "maxWireBytes": RichTextRules::MAX_WIRE_BYTES,
        "class": attribute(control, "class"),
        "text": {
            "uploadFailed": ctx.sdui("sdui-richtext-image-failed"),
            "tooLarge": ctx.sdui("sdui-file-too-large"),
            "unsupported": ctx.sdui("sdui-file-unsupported"),
            "uploading": ctx.sdui("sdui-richtext-image-uploading"),
            "tooLong": ctx.sdui("sdui-richtext-too-long"),
            "unsupportedContent": ctx.sdui("sdui-richtext-unsupported-content"),
        },
    });
    if let Some(template) = policy.image_template(ctx) {
        config["imageUrl"] = template.into();
        config["accept"] = accept(policy, ctx).into();
        if let Some(max_bytes) = &policy.limits.max_bytes {
            config["maxBytes"] = max_bytes.get(ctx).into();
        }
    }
    config.to_string()
}

/// 图片选择框。它不带 `name` 与 `data-livecell-*`，选中的文件由组件自己上传，不会被当成普通上传字段。
pub(super) fn render_file_input(policy: &Policy, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let attrs = AttrBag::new()
        .attr("type", "file")
        .boolean("hidden", true)
        .boolean("multiple", true)
        .attr("x-ref", "file")
        .attr("accept", accept(policy, ctx))
        // 选中的文件传完才写进文档，选择本身不能冒泡出去把表单标成未保存。
        .attr("x-on:input.stop", "")
        .attr("x-on:change.stop", "pick()");
    sink.render(view! { <input ..attrs> });
}

/// 选择框与编辑器共用的图片类型白名单。
fn accept(policy: &Policy, ctx: &ClosureCtx<'_>) -> String {
    policy
        .limits
        .accept
        .as_ref()
        .map(|accept| accept.get(ctx).join(","))
        .unwrap_or_default()
}

/// 可编辑元素的可访问名称、说明与校验状态，收成一个 JSON 对象。
pub(super) fn aria(prepared: &PreparedField<'_>, control: &AttrBag) -> String {
    let labelled = prepared.labelled(control.clone());
    let aria: Map<String, Value> = labelled
        .entries()
        .iter()
        .filter(|(name, _)| name.starts_with("aria-"))
        .filter_map(|(name, value)| Some((name.to_string(), value.as_deref()?.into())))
        .collect();
    Value::Object(aria).to_string()
}

fn attribute<'a>(attributes: &'a AttrBag, name: &str) -> &'a str {
    attributes
        .entries()
        .iter()
        .find(|(key, _)| key == name)
        .and_then(|(_, value)| value.as_deref())
        .unwrap_or_default()
}
