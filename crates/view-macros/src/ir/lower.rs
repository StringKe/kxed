use super::element::lower_html_element;
use super::finalize::{block_to_expr, escape_html_text};
use super::{IrMatchArm, LowerCtx, RawIrNode, lower_nodes_with_raw};
use crate::custom_nodes::ControlFlowNode;
use crate::preprocess::decode_prefixed_attr;
use proc_macro2::Ident;
use rstml::node::{Node, NodeAttribute, NodeBlock, NodeElement, NodeName};
use syn::Expr;
use syn::spanned::Spanned;

pub(super) fn lower_node(ctx: &mut LowerCtx<'_>, node: &Node<ControlFlowNode>) {
    match node {
        Node::Text(t) => {
            ctx.push_static(escape_html_text(&t.value_string()));
        }
        Node::RawText(r) => {
            ctx.push_static(escape_html_text(&r.to_string_best()));
        }
        Node::Comment(c) => {
            ctx.push_static("<!--");
            ctx.push_static(c.value.to_string_best());
            ctx.push_static("-->");
        }
        Node::Doctype(d) => {
            ctx.push_static("<!DOCTYPE ");
            ctx.push_static(d.value.to_string_best());
            ctx.push_static(">");
        }
        Node::Fragment(f) => {
            for child in &f.children {
                lower_node(ctx, child);
            }
        }
        Node::Block(b) => {
            if let NodeBlock::ValidBlock(block) = b {
                let expr = block_to_expr(block);
                let slot_id = ctx.alloc_slot();
                ctx.raw.push(RawIrNode::DynamicText {
                    slot_id,
                    expr,
                    emit_anchors: !ctx.in_raw_text,
                    rcdata_raw: false,
                });
            }
        }
        Node::Element(el) => {
            if is_component_element(el) {
                lower_component(ctx, el);
            } else {
                lower_html_element(ctx, el);
            }
        }
        Node::Custom(cf) => match cf {
            ControlFlowNode::If {
                cond,
                then_nodes,
                else_nodes,
            } => {
                let slot_id = ctx.alloc_slot();
                let then_tpl =
                    match lower_nodes_with_raw(then_nodes, ctx.in_raw_text, ctx.next_event_id) {
                        Ok(t) => t,
                        Err(errs) => {
                            ctx.errors.extend(errs);
                            return;
                        }
                    };
                let else_tpl = match else_nodes {
                    Some(en) => {
                        match lower_nodes_with_raw(en, ctx.in_raw_text, ctx.next_event_id) {
                            Ok(t) => Some(Box::new(t)),
                            Err(errs) => {
                                ctx.errors.extend(errs);
                                return;
                            }
                        }
                    }
                    None => None,
                };
                ctx.raw.push(RawIrNode::Conditional {
                    slot_id,
                    cond: cond.clone(),
                    then_tpl: Box::new(then_tpl),
                    else_tpl,
                    emit_anchors: !ctx.in_raw_text,
                });
            }
            ControlFlowNode::Match { scrutinee, arms } => {
                let slot_id = ctx.alloc_slot();
                let mut ir_arms = Vec::with_capacity(arms.len());
                for (idx, arm) in arms.iter().enumerate() {
                    match lower_nodes_with_raw(&arm.body_nodes, ctx.in_raw_text, ctx.next_event_id)
                    {
                        Ok(body_tpl) => {
                            ir_arms.push(IrMatchArm {
                                branch_id: (idx as u32) + 1,
                                pat: arm.pat.clone(),
                                guard: arm.guard.clone(),
                                body_tpl,
                            });
                        }
                        Err(errs) => ctx.errors.extend(errs),
                    }
                }
                ctx.raw.push(RawIrNode::Match {
                    slot_id,
                    scrutinee: scrutinee.clone(),
                    arms: ir_arms,
                    emit_anchors: !ctx.in_raw_text,
                });
            }
            ControlFlowNode::For {
                pat,
                iter,
                key_expr,
                body_nodes,
            } => {
                let slot_id = ctx.alloc_slot();
                let body_tpl =
                    match lower_nodes_with_raw(body_nodes, ctx.in_raw_text, ctx.next_event_id) {
                        Ok(t) => t,
                        Err(errs) => {
                            ctx.errors.extend(errs);
                            return;
                        }
                    };
                ctx.raw.push(RawIrNode::KeyedFor {
                    slot_id,
                    pat: pat.clone(),
                    iter: iter.clone(),
                    key_expr: key_expr.clone(),
                    body_tpl: Box::new(body_tpl),
                    emit_anchors: !ctx.in_raw_text,
                });
            }
            ControlFlowNode::Let { pat, ty, expr } => {
                ctx.raw.push(RawIrNode::Let {
                    pat: pat.clone(),
                    ty: ty.clone(),
                    expr: expr.clone(),
                });
            }
        },
    }
}

fn is_component_element(el: &NodeElement<ControlFlowNode>) -> bool {
    match &el.open_tag.name {
        NodeName::Path(path) => path
            .path
            .segments
            .last()
            .and_then(|seg| seg.ident.to_string().chars().next())
            .is_some_and(|ch| ch.is_ascii_uppercase()),
        _ => false,
    }
}

fn lower_component(ctx: &mut LowerCtx<'_>, el: &NodeElement<ControlFlowNode>) {
    let NodeName::Path(path) = &el.open_tag.name else {
        unreachable!("is_component_element guarantees NodeName::Path");
    };
    let mut props = Vec::new();
    for attr in &el.open_tag.attributes {
        match attr {
            NodeAttribute::Attribute(ka) => {
                let raw_key = ka.key.to_string();
                let (_, key_str) = decode_prefixed_attr(&raw_key);
                let ident = if key_str == "as" {
                    Ident::new_raw(&key_str, ka.key.span())
                } else {
                    Ident::new(&key_str, ka.key.span())
                };
                match ka.value() {
                    Some(expr) => props.push((ident, expr.clone())),
                    None => {
                        let lit_true: Expr = syn::parse_quote!(true);
                        props.push((ident, lit_true));
                    }
                }
            }
            NodeAttribute::Block(b) => {
                ctx.errors.push(syn::Error::new(
                    b.span(),
                    "attribute spread blocks are not supported on component tags",
                ));
            }
        }
    }

    let mut slots = Vec::new();
    let mut regular_children = Vec::new();

    for child in &el.children {
        if let Node::Element(child_el) = child {
            let child_name = child_el.open_tag.name.to_string();
            if let Some(slot_name) = child_name.strip_prefix("slot:") {
                let slot_ident = Ident::new(slot_name, child_el.open_tag.name.span());
                match lower_nodes_with_raw(&child_el.children, ctx.in_raw_text, ctx.next_event_id) {
                    Ok(tpl) => slots.push((slot_ident, tpl)),
                    Err(errs) => ctx.errors.extend(errs),
                }
                continue;
            }
        }
        regular_children.push(child.clone());
    }

    let children = if regular_children.is_empty() {
        None
    } else {
        match lower_nodes_with_raw(&regular_children, ctx.in_raw_text, ctx.next_event_id) {
            Ok(tpl) => Some(Box::new(tpl)),
            Err(errs) => {
                ctx.errors.extend(errs);
                None
            }
        }
    };

    let slot_id = ctx.alloc_slot();
    ctx.raw.push(RawIrNode::Component {
        slot_id,
        path: path.clone(),
        props,
        slots,
        children,
        emit_anchors: !ctx.in_raw_text,
    });
}
