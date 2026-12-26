use super::json::{JsonBudget, check_len, check_text, invalid};
use super::{LivecellLimits, RuntimeError, navigation_target, validate_http_url};
use crate::{
    Effect, MAX_BROWSER_EFFECT_KIND_BYTES, MAX_BROWSER_HTML_BYTES, MAX_BROWSER_JSON_ARRAY_ITEMS,
    MAX_BROWSER_JSON_STRING_BYTES, MAX_BROWSER_URL_BYTES, MAX_BROWSER_WIRE_FIELD_BYTES,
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
            validate_patch_templates(&frame.templates, budget, config)?;
            validate_patch_ops(&frame.ops, 4, budget, config)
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

fn validate_patch_templates(
    templates: &[crate::WireTemplateDef],
    budget: &mut JsonBudget,
    config: &LivecellLimits,
) -> Result<(), RuntimeError> {
    check_len(
        templates.len(),
        MAX_BROWSER_JSON_ARRAY_ITEMS,
        "patch templates",
    )?;
    for tpl in templates {
        budget.node(4)?;
        html_field(&tpl.html, budget, config)?;
    }
    Ok(())
}

fn validate_list_key(
    key: &kxed_view::ListKey,
    depth: usize,
    budget: &mut JsonBudget,
) -> Result<(), RuntimeError> {
    match key {
        kxed_view::ListKey::Str(value) => budget.field(
            value,
            depth,
            MAX_BROWSER_WIRE_FIELD_BYTES,
            true,
            "patch list key",
        ),
        kxed_view::ListKey::UInt(_) | kxed_view::ListKey::Int(_) => budget.node(depth),
    }
}

pub(super) fn validate_patch_ops(
    ops: &[crate::PatchOp],
    depth: usize,
    budget: &mut JsonBudget,
    config: &LivecellLimits,
) -> Result<(), RuntimeError> {
    check_len(ops.len(), MAX_BROWSER_JSON_ARRAY_ITEMS, "patch ops")?;
    for op in ops {
        budget.node(depth)?;
        match op {
            crate::PatchOp::ReplaceBlock { html, .. } | crate::PatchOp::FullSync { html } => {
                html_field(html, budget, config)?;
            }
            crate::PatchOp::RegionPatch { target, html } => {
                budget.field(
                    target,
                    depth + 1,
                    MAX_BROWSER_WIRE_FIELD_BYTES,
                    false,
                    "patch region target",
                )?;
                html_field(html, budget, config)?;
            }
            crate::PatchOp::RegionInsert {
                parent,
                before,
                html,
            } => {
                budget.field(
                    parent,
                    depth + 1,
                    MAX_BROWSER_WIRE_FIELD_BYTES,
                    false,
                    "patch region parent",
                )?;
                if let Some(anchor) = before {
                    budget.field(
                        anchor,
                        depth + 1,
                        MAX_BROWSER_WIRE_FIELD_BYTES,
                        false,
                        "patch region before",
                    )?;
                }
                html_field(html, budget, config)?;
            }
            crate::PatchOp::RegionRemove { target } => {
                budget.field(
                    target,
                    depth + 1,
                    MAX_BROWSER_WIRE_FIELD_BYTES,
                    false,
                    "patch region target",
                )?;
            }
            crate::PatchOp::RegionMove {
                parent,
                target,
                before,
            } => {
                budget.field(
                    parent,
                    depth + 1,
                    MAX_BROWSER_WIRE_FIELD_BYTES,
                    false,
                    "patch region parent",
                )?;
                budget.field(
                    target,
                    depth + 1,
                    MAX_BROWSER_WIRE_FIELD_BYTES,
                    false,
                    "patch region target",
                )?;
                if let Some(anchor) = before {
                    budget.field(
                        anchor,
                        depth + 1,
                        MAX_BROWSER_WIRE_FIELD_BYTES,
                        false,
                        "patch region before",
                    )?;
                }
            }
            crate::PatchOp::PatchChild { ops: child_ops, .. } => {
                validate_patch_ops(child_ops, depth + 1, budget, config)?;
            }
            crate::PatchOp::KeyedList { ops: keyed_ops, .. } => {
                check_len(
                    keyed_ops.len(),
                    MAX_BROWSER_JSON_ARRAY_ITEMS,
                    "keyed patch ops",
                )?;
                let item_depth = depth + 1;
                let key_depth = item_depth + 1;
                for keyed in keyed_ops {
                    budget.node(item_depth)?;
                    match keyed {
                        crate::KeyedPatchOp::Replace { key, html } => {
                            validate_list_key(key, key_depth, budget)?;
                            html_field(html, budget, config)?;
                        }
                        crate::KeyedPatchOp::InsertBefore {
                            before_key,
                            key,
                            html,
                        } => {
                            if let Some(before) = before_key {
                                validate_list_key(before, key_depth, budget)?;
                            }
                            validate_list_key(key, key_depth, budget)?;
                            html_field(html, budget, config)?;
                        }
                        crate::KeyedPatchOp::Patch { key, ops: item_ops } => {
                            validate_list_key(key, key_depth, budget)?;
                            validate_patch_ops(item_ops, key_depth, budget, config)?;
                        }
                        crate::KeyedPatchOp::Remove { key } => {
                            validate_list_key(key, key_depth, budget)?;
                        }
                        crate::KeyedPatchOp::MoveBefore { before_key, key } => {
                            if let Some(before) = before_key {
                                validate_list_key(before, key_depth, budget)?;
                            }
                            validate_list_key(key, key_depth, budget)?;
                        }
                    }
                }
            }
            crate::PatchOp::SetText { text, .. } => {
                budget.field(
                    text,
                    depth + 1,
                    MAX_BROWSER_JSON_STRING_BYTES,
                    true,
                    "patch text",
                )?;
            }
            crate::PatchOp::SetAttr { name, value, .. } => {
                budget.field(
                    name,
                    depth + 1,
                    MAX_BROWSER_WIRE_FIELD_BYTES,
                    false,
                    "patch attr name",
                )?;
                budget.field(
                    value,
                    depth + 1,
                    MAX_BROWSER_JSON_STRING_BYTES,
                    true,
                    "patch attr value",
                )?;
            }
            crate::PatchOp::RemoveAttr { name, .. } | crate::PatchOp::SetBoolProp { name, .. } => {
                budget.field(
                    name,
                    depth + 1,
                    MAX_BROWSER_WIRE_FIELD_BYTES,
                    false,
                    "patch attr name",
                )?;
            }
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
