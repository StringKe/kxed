use super::slot_body::{generate_let_stmt, generate_slot_call};
use crate::ir::IrNode;
use proc_macro2::TokenStream;
use quote::quote;

pub(super) fn nodes_have_ssr_anchors(nodes: &[IrNode]) -> bool {
    nodes.iter().any(|n| match n {
        IrNode::AttrAnchor { .. } => true,
        IrNode::DynamicText { emit_anchors, .. }
        | IrNode::Conditional { emit_anchors, .. }
        | IrNode::Match { emit_anchors, .. }
        | IrNode::KeyedFor { emit_anchors, .. }
        | IrNode::Component { emit_anchors, .. } => *emit_anchors,
        IrNode::RcdataScope(children) | IrNode::Scope(children) => nodes_have_ssr_anchors(children),
        _ => false,
    })
}

enum PendingStatic {
    Empty,
    ChunkRef(usize),
    Owned(String),
}

impl PendingStatic {
    fn push_chunk(&mut self, idx: usize, static_chunks: &[String]) {
        match self {
            Self::Empty => *self = Self::ChunkRef(idx),
            Self::ChunkRef(prev) => {
                let mut s = static_chunks[*prev].clone();
                s.push_str(&static_chunks[idx]);
                *self = Self::Owned(s);
            }
            Self::Owned(s) => s.push_str(&static_chunks[idx]),
        }
    }

    fn push_str(&mut self, part: &str, static_chunks: &[String]) {
        if part.is_empty() {
            return;
        }
        match self {
            Self::Empty => *self = Self::Owned(part.to_owned()),
            Self::ChunkRef(prev) => {
                let mut s = String::with_capacity(static_chunks[*prev].len() + part.len());
                s.push_str(&static_chunks[*prev]);
                s.push_str(part);
                *self = Self::Owned(s);
            }
            Self::Owned(s) => s.push_str(part),
        }
    }

    fn flush(&mut self, out: &mut Vec<TokenStream>) {
        match std::mem::replace(self, Self::Empty) {
            Self::Empty => {}
            Self::ChunkRef(idx) => {
                out.push(quote! {
                    __kx_sink.buf.push_static(__KX_STATIC_CHUNKS[#idx]);
                });
            }
            Self::Owned(lit) => {
                out.push(quote! {
                    __kx_sink.buf.push_static(#lit);
                });
            }
        }
    }
}

pub(super) fn generate_ssr_stmts_coalesced(
    nodes: &[IrNode],
    static_chunks: &[String],
    core: &TokenStream,
    anchored: bool,
    inline_slots: bool,
) -> Vec<TokenStream> {
    let mut out = Vec::new();
    let mut pending = PendingStatic::Empty;
    for node in nodes {
        match node {
            IrNode::StaticChunk(idx) => {
                pending.push_chunk(*idx, static_chunks);
            }
            IrNode::AttrAnchor { slots } => {
                if anchored {
                    pending.push_str(" data-kx-s=\"", static_chunks);
                    pending.push_str(slots, static_chunks);
                    pending.push_str("\"", static_chunks);
                }
            }
            IrNode::RcdataScope(children) => {
                pending.flush(&mut out);
                let child_stmts = generate_ssr_stmts_coalesced(
                    children,
                    static_chunks,
                    core,
                    false,
                    inline_slots,
                );
                out.push(quote! {
                    __kx_sink.with_rcdata(|__kx_sink| {
                        #(#child_stmts)*
                    });
                });
            }
            IrNode::Scope(children) => {
                pending.flush(&mut out);
                let child_stmts = generate_ssr_stmts_coalesced(
                    children,
                    static_chunks,
                    core,
                    anchored,
                    inline_slots,
                );
                out.push(quote! {
                    {
                        #(#child_stmts)*
                    }
                });
            }
            IrNode::Let { pat, ty, expr } => {
                pending.flush(&mut out);
                out.push(generate_let_stmt(pat, ty.as_deref(), expr));
            }
            IrNode::DynamicText {
                slot_id,
                expr,
                emit_anchors,
                ..
            } => {
                if anchored && *emit_anchors {
                    pending.push_str("<!--kx:t-->", static_chunks);
                }
                pending.flush(&mut out);
                out.push(quote! {
                    #core::render::RenderSsr::render_in_dynamic_slot(&(#expr), #slot_id, __kx_sink);
                });
                if anchored && *emit_anchors {
                    pending.push_str("<!--/kx:t-->", static_chunks);
                }
            }
            IrNode::DynamicAttr { name, expr, .. } => {
                pending.flush(&mut out);
                let prefix = format!(" {name}=\"");
                out.push(quote! {
                    #core::render::RenderAttrValue::write_attr_to(&(#expr), #prefix, __kx_sink.buf);
                });
            }
            IrNode::DynamicBoolAttr { name, expr, .. } => {
                pending.flush(&mut out);
                let prefix = format!(" {name}");
                out.push(quote! {
                    if #expr {
                        __kx_sink.buf.push_static(#prefix);
                    }
                });
            }
            IrNode::AttrSpread { expr, .. } => {
                pending.flush(&mut out);
                out.push(quote! {
                    #core::render::RenderAttrs::write_attrs_to(&(#expr), __kx_sink.buf);
                });
            }
            IrNode::EventAttr {
                event_name,
                handler_id,
            } => {
                pending.flush(&mut out);
                let prefix = format!(" data-kx-on-{event_name}=\"");
                out.push(quote! {
                    __kx_sink.buf.push_static(#prefix);
                    let __kx_ev_id = __kx_sink.emit_event_handler_id(#handler_id);
                    __kx_sink.buf.push_u64(::core::primitive::u64::from(__kx_ev_id));
                    __kx_sink.buf.push_static("\"");
                });
            }
            IrNode::Conditional {
                slot_id,
                emit_anchors,
                ..
            }
            | IrNode::Match {
                slot_id,
                emit_anchors,
                ..
            }
            | IrNode::KeyedFor {
                slot_id,
                emit_anchors,
                ..
            }
            | IrNode::Component {
                slot_id,
                emit_anchors,
                ..
            } => {
                if anchored && *emit_anchors {
                    pending.push_str(&format!("<!--kx:b:{slot_id}-->"), static_chunks);
                }
                pending.flush(&mut out);
                out.push(generate_slot_call(
                    node,
                    *slot_id,
                    quote!(#core::render::SlotOp::Ssr(__kx_sink)),
                    inline_slots,
                    core,
                ));
                if anchored && *emit_anchors {
                    pending.push_str(&format!("<!--/kx:b:{slot_id}-->"), static_chunks);
                }
            }
        }
    }
    pending.flush(&mut out);
    out
}
