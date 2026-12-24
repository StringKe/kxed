//! 上传入口上的文案。提示由字段已声明的准入条件生成，三种入口（按钮、拖放区、图片墙）共用，下游不用再写一遍。

use super::{descriptor::FilePolicy, list::human_size, ImageHints};
use crate::sdui::{view, ClosureCtx, MessageArg, RenderSink};

/// 拖放区的主文案。`replace` 为真时字段是单文件且已有文件，主文案改成替换。
pub(super) fn render_title(ctx: &ClosureCtx<'_>, replace: bool, sink: &mut RenderSink<'_>) {
    let title = ctx.sdui(if replace {
        "sdui-upload-dropzone-replace"
    } else {
        "sdui-upload-dropzone-title"
    });
    sink.render(view! { <span class="kxed-file-dropzone-title">{title.as_str()}</span> });
}

/// 准入条件一项也没声明时整块省掉。
pub(super) fn render_hint(
    ctx: &ClosureCtx<'_>,
    policy: &FilePolicy,
    hints: Option<&ImageHints>,
    multiple: bool,
    sink: &mut RenderSink<'_>,
) {
    let parts = hint_parts(ctx, policy, hints, multiple);
    sink.render(view! {
        @if !parts.is_empty() {
            <span class="kxed-upload-hint">
                @for (kind, text) in &parts {
                    <span data-hint-kind=*kind>{text.as_str()}</span>
                }
            </span>
        }
    });
}

fn hint_parts(
    ctx: &ClosureCtx<'_>,
    policy: &FilePolicy,
    hints: Option<&ImageHints>,
    multiple: bool,
) -> Vec<(&'static str, String)> {
    let text = |key: &str, name: &str, value: String| {
        ctx.sdui_with(key, &[(name, MessageArg::Text(value))])
    };
    let mut parts = Vec::new();
    if let Some(types) = accept_label(ctx, policy) {
        parts.push(("accept", text("sdui-upload-hint-accept", "types", types)));
    }
    if let Some(max) = policy.max_bytes {
        let size = human_size(max);
        parts.push(("max-size", text("sdui-upload-hint-max-size", "size", size)));
    }
    if let Some(max) = policy.max_files.filter(|_| multiple) {
        let count = [("count", MessageArg::Number(max as f64))];
        parts.push((
            "max-files",
            ctx.sdui_with("sdui-upload-hint-max-files", &count),
        ));
    }
    let filled = |value: &Option<String>| value.clone().filter(|v| !v.is_empty());
    if let Some(size) = hints.and_then(|h| filled(&h.dimensions_hint)) {
        parts.push((
            "dimensions",
            text("sdui-upload-hint-dimensions", "size", size),
        ));
    }
    if let Some(ratio) = hints.and_then(|h| filled(&h.aspect_ratio)) {
        parts.push((
            "aspect-ratio",
            text("sdui-upload-hint-ratio", "ratio", ratio),
        ));
    }
    parts
}

/// `image/png` 写成 PNG，`.pdf` 写成 PDF，`image/*` 写成「图片」，其他通配原样保留。带厂商前缀的子类型没有短名字，略去不显示。
fn accept_label(ctx: &ClosureCtx<'_>, policy: &FilePolicy) -> Option<String> {
    let mut names: Vec<String> = Vec::new();
    for rule in &policy.accepted_types {
        let name = match (rule.strip_prefix('.'), rule.split_once('/')) {
            (Some(extension), _) => extension.to_ascii_uppercase(),
            (None, Some((_, subtype))) if subtype.contains('.') => continue,
            (None, Some((_, subtype))) if subtype != "*" => {
                let short = subtype.trim_start_matches("x-");
                short
                    .split('+')
                    .next()
                    .unwrap_or(short)
                    .to_ascii_uppercase()
            }
            _ if rule == "image/*" => ctx.sdui("sdui-upload-hint-images"),
            _ => rule.clone(),
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    if names.is_empty() {
        return policy
            .images_only
            .then(|| ctx.sdui("sdui-upload-hint-images"));
    }
    Some(names.join(", "))
}
