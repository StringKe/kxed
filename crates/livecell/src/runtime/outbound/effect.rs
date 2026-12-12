use super::json::{check_text, invalid, JsonBudget};
use super::{navigation_target, validate_http_url, LivecellLimits, RuntimeError};
use crate::{
    Effect, MAX_BROWSER_EFFECT_KIND_BYTES, MAX_BROWSER_HTML_BYTES, MAX_BROWSER_URL_BYTES,
    MAX_BROWSER_WIRE_FIELD_BYTES,
};

pub(super) fn effect_fields(
    effect: &Effect,
    budget: &mut JsonBudget,
    config: &LivecellLimits,
) -> Result<(), RuntimeError> {
    budget.node(2)?;
    budget.node(3)?;
    match effect {
        Effect::Morph { target, html } | Effect::Append { target, html } => {
            budget.field(
                target,
                3,
                MAX_BROWSER_WIRE_FIELD_BYTES,
                false,
                "effect target",
            )?;
            html_field(html, budget, config)
        }
        Effect::Patch { target, frame } => {
            budget.field(
                target,
                3,
                MAX_BROWSER_WIRE_FIELD_BYTES,
                false,
                "effect target",
            )?;
            validate_patch_ops(&frame.ops, budget, config)
        }
        Effect::Redirect { url } => {
            budget.field(url, 3, MAX_BROWSER_URL_BYTES, false, "effect url")?;
            validate_http_url(url, "redirect url")
        }
        Effect::Navigate { url } => {
            budget.field(url, 3, MAX_BROWSER_URL_BYTES, false, "effect url")?;
            navigation_target(url)
                .map(|_| ())
                .map_err(|_| RuntimeError::InvalidResponse("navigate url"))
        }
        Effect::Validation { errors } => budget.json(errors, 3),
        Effect::Event { name, payload } => {
            budget.field(name, 3, MAX_BROWSER_WIRE_FIELD_BYTES, false, "effect name")?;
            budget.json(payload, 3)
        }
        // Remount 只由框架合成，reason 是两值枚举，序列化体积固定为两字段。
        Effect::Remount { .. } => Ok(()),
        Effect::Custom { kind, payload } => {
            check_text(kind, MAX_BROWSER_EFFECT_KIND_BYTES, false, "effect kind")?;
            if crate::protocol::RESERVED_EFFECT_KINDS.contains(&kind.as_str()) {
                return invalid("custom effect kind");
            }
            budget.json(payload, 3)
        }
        Effect::StreamInsert {
            name,
            key,
            html,
            at,
        } => {
            stream_fields(name, key, budget)?;
            html_field(html, budget, config)?;
            if !has_element(html) {
                return invalid("stream item html");
            }
            budget.node(3)?;
            if at.max_items().is_some() {
                budget.node(3)?;
            }
            Ok(())
        }
        Effect::StreamDelete { name, key } => stream_fields(name, key, budget),
    }
}

fn html_field(
    html: &str,
    budget: &mut JsonBudget,
    config: &LivecellLimits,
) -> Result<(), RuntimeError> {
    let limit = config.max_html_bytes.min(MAX_BROWSER_HTML_BYTES);
    budget.field(html, 3, limit, true, "html bytes")
}

fn validate_patch_ops(
    ops: &[crate::PatchOp],
    budget: &mut JsonBudget,
    config: &LivecellLimits,
) -> Result<(), RuntimeError> {
    for op in ops {
        budget.node(4)?;
        match op {
            crate::PatchOp::ReplaceBlock { html, .. } | crate::PatchOp::FullSync { html } => {
                html_field(html, budget, config)?;
            }
            crate::PatchOp::PatchChild { ops: child_ops, .. } => {
                validate_patch_ops(child_ops, budget, config)?;
            }
            crate::PatchOp::KeyedList { ops: keyed_ops, .. } => {
                for keyed in keyed_ops {
                    budget.node(5)?;
                    match keyed {
                        crate::KeyedPatchOp::Replace { html, .. }
                        | crate::KeyedPatchOp::InsertBefore { html, .. } => {
                            html_field(html, budget, config)?;
                        }
                        crate::KeyedPatchOp::Patch { ops: item_ops, .. } => {
                            validate_patch_ops(item_ops, budget, config)?;
                        }
                        crate::KeyedPatchOp::Remove { .. }
                        | crate::KeyedPatchOp::MoveBefore { .. } => {}
                    }
                }
            }
            crate::PatchOp::SetText { .. }
            | crate::PatchOp::SetAttr { .. }
            | crate::PatchOp::RemoveAttr { .. }
            | crate::PatchOp::SetBoolProp { .. } => {}
        }
    }
    Ok(())
}

/// 列表项是 html 解析出的第一个元素：只有文本、注释或空串时浏览器没有可插入的项。
/// 注释与 `<!`、`<?` 开头的声明按 HTML 解析规则跳到下一个 `>`（注释到 `-->`）。
fn has_element(html: &str) -> bool {
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        let tail = &rest[start + 1..];
        if tail.starts_with(|next: char| next.is_ascii_alphabetic()) {
            return true;
        }
        let close = if let Some(comment) = tail.strip_prefix("!--") {
            comment.find("-->").map(|end| 3 + end + 3)
        } else if tail.starts_with(['!', '?']) {
            tail.find('>').map(|end| end + 1)
        } else {
            Some(0)
        };
        let Some(close) = close else {
            return false;
        };
        rest = &tail[close..];
    }
    false
}

fn stream_fields(name: &str, key: &str, budget: &mut JsonBudget) -> Result<(), RuntimeError> {
    budget.field(name, 3, MAX_BROWSER_WIRE_FIELD_BYTES, false, "stream name")?;
    budget.field(key, 3, MAX_BROWSER_WIRE_FIELD_BYTES, false, "stream key")
}
