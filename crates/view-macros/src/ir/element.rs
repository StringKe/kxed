use super::finalize::{block_to_expr, escape_html_attr};
use super::lower::lower_node;
use super::{AttrCheck, LowerCtx, RawIrNode};
use crate::custom_nodes::ControlFlowNode;
use crate::elements_map::{
    attr_to_check_ident, html_element_struct, html_void_elements, is_boolean_html_attr,
    is_escape_hatch_attr, is_rcdata_or_raw_text_element, is_safe_static_url, is_url_attr,
};
use crate::preprocess::decode_prefixed_attr;
use rstml::node::{
    KVAttributeValue, KeyedAttributeValue, Node, NodeAttribute, NodeBlock, NodeElement,
};
use syn::spanned::Spanned;
use syn::{Expr, Lit};

pub(super) fn lower_html_element(ctx: &mut LowerCtx<'_>, el: &NodeElement<ControlFlowNode>) {
    let tag = el.open_tag.name.to_string();
    let element_struct = html_element_struct(&tag);

    ctx.push_static("<");
    ctx.push_static(&tag);

    let mut attr_slot_ids: Vec<u32> = Vec::new();

    for attr in &el.open_tag.attributes {
        match attr {
            NodeAttribute::Block(NodeBlock::ValidBlock(block)) => {
                let expr = block_to_expr(block);
                let spread_expr = match expr {
                    Expr::Range(range) if range.start.is_none() => match range.end {
                        Some(inner) => *inner,
                        None => {
                            ctx.errors.push(syn::Error::new(
                                block.span(),
                                "attribute spread requires a target expression, e.g. `..attrs`",
                            ));
                            continue;
                        }
                    },
                    other => other,
                };
                let slot_id = ctx.alloc_slot();
                attr_slot_ids.push(slot_id);
                ctx.raw.push(RawIrNode::AttrSpread {
                    slot_id,
                    expr: spread_expr,
                    rcdata_raw: false,
                });
            }
            NodeAttribute::Block(NodeBlock::Invalid(_)) => {}
            NodeAttribute::Attribute(ka) => {
                let raw_key = ka.key.to_string();
                let key_span = ka.key.span();
                let (kind, decoded_key) = decode_prefixed_attr(&raw_key);

                if let Some(event_name) = decoded_key.strip_prefix("on:") {
                    if let Some(expr) = ka.value() {
                        let handler_id = ctx.alloc_event(event_name.to_string(), expr.clone());
                        ctx.raw.push(RawIrNode::EventAttr {
                            event_name: event_name.to_string(),
                            handler_id,
                        });
                    } else {
                        ctx.errors.push(syn::Error::new(
                            key_span,
                            format!("event handler `on:{event_name}` requires a closure value"),
                        ));
                    }
                    continue;
                }

                if kind == "normal"
                    && !is_escape_hatch_attr(&decoded_key)
                    && let Some(el_struct) = element_struct
                    && let Some(check_ident) = attr_to_check_ident(&decoded_key, key_span)
                {
                    ctx.attr_checks.push(AttrCheck {
                        element_struct: el_struct,
                        attr_ident: check_ident,
                    });
                }

                match &ka.possible_value {
                    KeyedAttributeValue::None => {
                        ctx.push_static(" ");
                        ctx.push_static(&decoded_key);
                    }
                    KeyedAttributeValue::Binding(_) => {
                        ctx.errors.push(syn::Error::new(
                            key_span,
                            "function binding syntax `attr(x)` is not supported on HTML elements",
                        ));
                    }
                    KeyedAttributeValue::Value(val) => match &val.value {
                        KVAttributeValue::InvalidBraced(_) => {}
                        KVAttributeValue::Expr(expr) => {
                            if let Expr::Lit(lit_expr) = expr {
                                match &lit_expr.lit {
                                    Lit::Bool(b) => {
                                        if b.value {
                                            ctx.push_static(" ");
                                            ctx.push_static(&decoded_key);
                                        }
                                        continue;
                                    }
                                    Lit::Str(s) => {
                                        let val_str = s.value();
                                        if is_url_attr(&decoded_key)
                                            && !is_safe_static_url(&val_str)
                                        {
                                            ctx.errors.push(syn::Error::new(
                                                s.span(),
                                                format!(
                                                    "unsafe URL scheme in `{decoded_key}` attribute"
                                                ),
                                            ));
                                            continue;
                                        }
                                        ctx.push_static(" ");
                                        ctx.push_static(&decoded_key);
                                        ctx.push_static("=\"");
                                        ctx.push_static(escape_html_attr(&val_str));
                                        ctx.push_static("\"");
                                        continue;
                                    }
                                    Lit::Int(i) => {
                                        ctx.push_static(" ");
                                        ctx.push_static(&decoded_key);
                                        ctx.push_static("=\"");
                                        ctx.push_static(i.base10_digits());
                                        ctx.push_static("\"");
                                        continue;
                                    }
                                    _ => {}
                                }
                            }

                            let slot_id = ctx.alloc_slot();
                            attr_slot_ids.push(slot_id);
                            if is_boolean_html_attr(&decoded_key) {
                                ctx.raw.push(RawIrNode::DynamicBoolAttr {
                                    slot_id,
                                    name: decoded_key,
                                    expr: expr.clone(),
                                    rcdata_raw: false,
                                });
                            } else {
                                ctx.raw.push(RawIrNode::DynamicAttr {
                                    slot_id,
                                    name: decoded_key,
                                    expr: expr.clone(),
                                    rcdata_raw: false,
                                });
                            }
                        }
                    },
                }
            }
        }
    }

    let is_void = html_void_elements().contains(tag.as_str());
    let enters_rcdata = !is_void && is_rcdata_or_raw_text_element(&tag);

    if enters_rcdata && !el.children.is_empty() {
        let prev_raw = ctx.in_raw_text;
        ctx.in_raw_text = true;
        let saved_raw = std::mem::take(&mut ctx.raw);
        for child in &el.children {
            lower_node(ctx, child);
        }
        let mut child_raw = std::mem::replace(&mut ctx.raw, saved_raw);
        ctx.in_raw_text = prev_raw;

        let is_single_textarea_text = tag.eq_ignore_ascii_case("textarea")
            && child_raw.len() == 1
            && matches!(child_raw[0], RawIrNode::DynamicText { .. });

        if is_single_textarea_text {
            if let RawIrNode::DynamicText { slot_id, .. } = &child_raw[0] {
                attr_slot_ids.push(*slot_id);
            }
        } else {
            collect_and_mark_rcdata_slots(&mut child_raw, &mut attr_slot_ids);
        }

        if !attr_slot_ids.is_empty() && !ctx.in_raw_text {
            push_attr_anchor(ctx, &attr_slot_ids);
        }
        ctx.push_static(">");

        let has_dynamic = child_raw.iter().any(|n| !matches!(n, RawIrNode::Static(_)));
        if has_dynamic {
            ctx.raw.push(RawIrNode::RcdataScope(child_raw));
        } else {
            for node in child_raw {
                if let RawIrNode::Static(s) = node {
                    ctx.push_static(s);
                }
            }
        }
        ctx.push_static("</");
        ctx.push_static(&tag);
        ctx.push_static(">");
        return;
    }

    if !attr_slot_ids.is_empty() && !ctx.in_raw_text {
        push_attr_anchor(ctx, &attr_slot_ids);
    }

    ctx.push_static(">");

    if !is_void {
        let prev_raw = ctx.in_raw_text;
        if enters_rcdata {
            ctx.in_raw_text = true;
        }
        if has_direct_let(&el.children) {
            let saved_raw = std::mem::take(&mut ctx.raw);
            for child in &el.children {
                lower_node(ctx, child);
            }
            let child_raw = std::mem::replace(&mut ctx.raw, saved_raw);
            ctx.raw.push(RawIrNode::Scope(child_raw));
        } else {
            for child in &el.children {
                lower_node(ctx, child);
            }
        }
        ctx.in_raw_text = prev_raw;
        ctx.push_static("</");
        ctx.push_static(&tag);
        ctx.push_static(">");
    }
}

fn has_direct_let(children: &[Node<ControlFlowNode>]) -> bool {
    children.iter().any(|child| match child {
        Node::Custom(ControlFlowNode::Let { .. }) => true,
        Node::Fragment(f) => has_direct_let(&f.children),
        _ => false,
    })
}

fn push_attr_anchor(ctx: &mut LowerCtx<'_>, attr_slot_ids: &[u32]) {
    let mut slots = String::new();
    for (idx, id) in attr_slot_ids.iter().enumerate() {
        if idx > 0 {
            slots.push(',');
        }
        slots.push_str(&id.to_string());
    }
    ctx.raw.push(RawIrNode::AttrAnchor { slots });
}

fn collect_and_mark_rcdata_slots(nodes: &mut [RawIrNode], slot_ids: &mut Vec<u32>) {
    for node in nodes {
        match node {
            RawIrNode::DynamicText {
                slot_id,
                rcdata_raw,
                ..
            }
            | RawIrNode::DynamicAttr {
                slot_id,
                rcdata_raw,
                ..
            }
            | RawIrNode::DynamicBoolAttr {
                slot_id,
                rcdata_raw,
                ..
            }
            | RawIrNode::AttrSpread {
                slot_id,
                rcdata_raw,
                ..
            } => {
                *rcdata_raw = true;
                slot_ids.push(*slot_id);
            }
            RawIrNode::RcdataScope(children) | RawIrNode::Scope(children) => {
                collect_and_mark_rcdata_slots(children, slot_ids);
            }
            RawIrNode::Conditional { slot_id, .. }
            | RawIrNode::Match { slot_id, .. }
            | RawIrNode::KeyedFor { slot_id, .. }
            | RawIrNode::Component { slot_id, .. } => {
                slot_ids.push(*slot_id);
            }
            _ => {}
        }
    }
}
