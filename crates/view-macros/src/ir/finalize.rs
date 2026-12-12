use super::{IrNode, RawIrNode};
use syn::{Expr, Stmt};

pub(super) fn finalize_raw_nodes(
    raw_nodes: Vec<RawIrNode>,
    static_chunks: &mut Vec<String>,
    hasher: &mut Fnv1a32,
) -> Vec<IrNode> {
    let mut ir_nodes = Vec::with_capacity(raw_nodes.len());
    for raw in raw_nodes {
        match raw {
            RawIrNode::Static(s) => {
                hasher.update(b"S:");
                hasher.update(&(s.len() as u64).to_le_bytes());
                hasher.update(s.as_bytes());
                let idx = static_chunks.len();
                static_chunks.push(s);
                ir_nodes.push(IrNode::StaticChunk(idx));
            }
            RawIrNode::RcdataScope(children) => {
                hasher.update(b"R:[");
                let inner = finalize_raw_nodes(children, static_chunks, hasher);
                hasher.update(b"]");
                ir_nodes.push(IrNode::RcdataScope(inner));
            }
            RawIrNode::Scope(children) => {
                let inner = finalize_raw_nodes(children, static_chunks, hasher);
                ir_nodes.push(IrNode::Scope(inner));
            }
            RawIrNode::Let { pat, ty, expr } => {
                hasher.update(b"L:");
                ir_nodes.push(IrNode::Let { pat, ty, expr });
            }
            RawIrNode::DynamicText {
                slot_id,
                expr,
                emit_anchors,
                rcdata_raw,
            } => {
                hasher.update(b"T:");
                hasher.update(&slot_id.to_le_bytes());
                ir_nodes.push(IrNode::DynamicText {
                    slot_id,
                    expr,
                    emit_anchors,
                    rcdata_raw,
                });
            }
            RawIrNode::DynamicAttr {
                slot_id,
                name,
                expr,
                rcdata_raw,
            } => {
                hasher.update(b"A:");
                hasher.update(name.as_bytes());
                hasher.update(&slot_id.to_le_bytes());
                ir_nodes.push(IrNode::DynamicAttr {
                    slot_id,
                    name,
                    expr,
                    rcdata_raw,
                });
            }
            RawIrNode::DynamicBoolAttr {
                slot_id,
                name,
                expr,
                rcdata_raw,
            } => {
                hasher.update(b"B:");
                hasher.update(name.as_bytes());
                hasher.update(&slot_id.to_le_bytes());
                ir_nodes.push(IrNode::DynamicBoolAttr {
                    slot_id,
                    name,
                    expr,
                    rcdata_raw,
                });
            }
            RawIrNode::AttrSpread {
                slot_id,
                expr,
                rcdata_raw,
            } => {
                hasher.update(b"P:");
                hasher.update(&slot_id.to_le_bytes());
                ir_nodes.push(IrNode::AttrSpread {
                    slot_id,
                    expr,
                    rcdata_raw,
                });
            }
            RawIrNode::AttrAnchor { slots } => {
                hasher.update(b"X:");
                hasher.update(slots.as_bytes());
                ir_nodes.push(IrNode::AttrAnchor { slots });
            }
            RawIrNode::EventAttr {
                event_name,
                handler_id,
            } => {
                hasher.update(b"E:");
                hasher.update(event_name.as_bytes());
                hasher.update(&handler_id.to_le_bytes());
                ir_nodes.push(IrNode::EventAttr {
                    event_name,
                    handler_id,
                });
            }
            RawIrNode::Conditional {
                slot_id,
                cond,
                then_tpl,
                else_tpl,
                emit_anchors,
            } => {
                hasher.update(b"C:");
                hasher.update(&slot_id.to_le_bytes());
                hasher.update(&then_tpl.template_id.to_le_bytes());
                if let Some(ref e) = else_tpl {
                    hasher.update(&e.template_id.to_le_bytes());
                }
                ir_nodes.push(IrNode::Conditional {
                    slot_id,
                    cond,
                    then_tpl,
                    else_tpl,
                    emit_anchors,
                });
            }
            RawIrNode::Match {
                slot_id,
                scrutinee,
                arms,
                emit_anchors,
            } => {
                hasher.update(b"M:");
                hasher.update(&slot_id.to_le_bytes());
                for arm in &arms {
                    hasher.update(&arm.branch_id.to_le_bytes());
                    hasher.update(&arm.body_tpl.template_id.to_le_bytes());
                }
                ir_nodes.push(IrNode::Match {
                    slot_id,
                    scrutinee,
                    arms,
                    emit_anchors,
                });
            }
            RawIrNode::KeyedFor {
                slot_id,
                pat,
                iter,
                key_expr,
                body_tpl,
                emit_anchors,
            } => {
                hasher.update(if key_expr.is_some() { b"F:" } else { b"U:" });
                hasher.update(&slot_id.to_le_bytes());
                hasher.update(&body_tpl.template_id.to_le_bytes());
                ir_nodes.push(IrNode::KeyedFor {
                    slot_id,
                    pat,
                    iter,
                    key_expr,
                    body_tpl,
                    emit_anchors,
                });
            }
            RawIrNode::Component {
                slot_id,
                path,
                props,
                slots,
                children,
                emit_anchors,
            } => {
                hasher.update(b"K:");
                hasher.update(&slot_id.to_le_bytes());
                ir_nodes.push(IrNode::Component {
                    slot_id,
                    path,
                    props,
                    slots,
                    children,
                    emit_anchors,
                });
            }
        }
    }
    ir_nodes
}

pub(super) fn block_to_expr(block: &syn::Block) -> Expr {
    if block.stmts.len() == 1
        && let Stmt::Expr(expr, None) = &block.stmts[0]
    {
        return expr.clone();
    }
    Expr::Block(syn::ExprBlock {
        attrs: Vec::new(),
        label: None,
        block: block.clone(),
    })
}

pub(super) fn escape_html_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

pub(super) fn escape_html_attr(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

pub(super) struct Fnv1a32(u64);

impl Fnv1a32 {
    pub(super) fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    pub(super) fn update(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    pub(super) fn finish(self) -> u32 {
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^= x >> 31;
        let folded = (x as u32) ^ ((x >> 32) as u32);
        if folded == 0 { 1 } else { folded }
    }
}
