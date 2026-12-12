use proc_macro2::{Ident, Span};
use rstml::node::{
    KVAttributeValue, KeyedAttributeValue, Node, NodeAttribute, NodeBlock, NodeElement, NodeName,
};
use syn::spanned::Spanned;
use syn::{Expr, ExprPath, Lit, Pat, Stmt};

use crate::custom_nodes::ControlFlowNode;
use crate::elements_map::{
    attr_to_check_ident, html_element_struct, html_void_elements, is_boolean_html_attr,
    is_escape_hatch_attr, is_rcdata_or_raw_text_element, is_safe_static_url, is_url_attr,
};
use crate::preprocess::decode_prefixed_attr;

/// Compile-time HTML attribute type-check record (emitted as zero-cost method check).
#[derive(Clone, Debug)]
pub struct AttrCheck {
    pub element_struct: &'static str,
    pub attr_ident: Ident,
}

/// Unified compile-time IR template (output of parser + optimizer, input to codegen).
#[derive(Clone, Debug)]
pub struct IrTemplate {
    pub template_id: u32,
    pub nodes: Vec<IrNode>,
    pub static_chunks: Vec<String>,
    pub slot_count: u32,
    pub events: Vec<IrEventHandler>,
    pub attr_checks: Vec<AttrCheck>,
}

#[derive(Clone, Debug)]
pub struct IrEventHandler {
    pub handler_id: u32,
    #[allow(dead_code)]
    pub event: String,
    pub expr: Expr,
}

#[derive(Clone, Debug)]
pub struct IrMatchArm {
    pub branch_id: u32,
    pub pat: Pat,
    pub guard: Option<Expr>,
    pub body_tpl: IrTemplate,
}

#[derive(Clone, Debug)]
pub enum IrNode {
    /// Index into `IrTemplate::static_chunks` (merged contiguous `&'static str`).
    StaticChunk(usize),
    /// RCDATA / RawText scope (`<textarea>`/`<title>`/`<style>`/`<script>`):
    /// wraps children in `RenderSink::with_rcdata` so nested components also suppress `<!--kx:*-->`.
    RcdataScope(Vec<IrNode>),
    /// Dynamic text expression inside `<!--kx:t-->...<!--/kx:t-->`.
    DynamicText {
        slot_id: u32,
        expr: Expr,
        emit_anchors: bool,
    },
    /// Dynamic string/optional attribute `name={expr}`.
    DynamicAttr {
        slot_id: u32,
        name: String,
        expr: Expr,
    },
    /// Dynamic boolean attribute `disabled={expr}`.
    DynamicBoolAttr {
        slot_id: u32,
        name: String,
        expr: Expr,
    },
    /// Attribute spread `..attrs` / `{..attrs}`.
    AttrSpread {
        slot_id: u32,
        expr: Expr,
    },
    /// Element dynamic-attribute hydration anchor (`data-kx-s="0"` / `data-kx-s="0,1"`).
    AttrAnchor {
        slots: String,
    },
    /// Scoped DOM event binding attribute (`data-kx-on-{event_name}="{scoped_handler_id}"`).
    EventAttr {
        event_name: String,
        handler_id: u32,
    },
    /// Conditional branch `@if cond { ... } else { ... }` inside `<!--kx:b:N-->...<!--/kx:b:N-->`.
    Conditional {
        slot_id: u32,
        cond: Expr,
        then_tpl: Box<IrTemplate>,
        else_tpl: Option<Box<IrTemplate>>,
        emit_anchors: bool,
    },
    /// Pattern match `@match expr { pat => { ... }, ... }` inside `<!--kx:b:N-->...<!--/kx:b:N-->`.
    Match {
        slot_id: u32,
        scrutinee: Expr,
        arms: Vec<IrMatchArm>,
        emit_anchors: bool,
    },
    /// Keyed list `@for pat in iter key=expr { ... }` inside `<!--kx:b:N-->...<!--/kx:b:N-->`.
    KeyedFor {
        slot_id: u32,
        pat: Box<Pat>,
        iter: Box<Expr>,
        key_expr: Box<Expr>,
        body_tpl: Box<IrTemplate>,
        emit_anchors: bool,
    },
    /// Component invocation `<Card title=...><slot:header>...</slot:header>...</Card>`.
    Component {
        slot_id: u32,
        path: ExprPath,
        props: Vec<(Ident, Expr)>,
        slots: Vec<(Ident, IrTemplate)>,
        children: Option<Box<IrTemplate>>,
        emit_anchors: bool,
    },
}

enum RawIrNode {
    Static(String),
    RcdataScope(Vec<RawIrNode>),
    DynamicText {
        slot_id: u32,
        expr: Expr,
        emit_anchors: bool,
    },
    DynamicAttr {
        slot_id: u32,
        name: String,
        expr: Expr,
    },
    DynamicBoolAttr {
        slot_id: u32,
        name: String,
        expr: Expr,
    },
    AttrSpread {
        slot_id: u32,
        expr: Expr,
    },
    AttrAnchor {
        slots: String,
    },
    EventAttr {
        event_name: String,
        handler_id: u32,
    },
    Conditional {
        slot_id: u32,
        cond: Expr,
        then_tpl: Box<IrTemplate>,
        else_tpl: Option<Box<IrTemplate>>,
        emit_anchors: bool,
    },
    Match {
        slot_id: u32,
        scrutinee: Expr,
        arms: Vec<IrMatchArm>,
        emit_anchors: bool,
    },
    KeyedFor {
        slot_id: u32,
        pat: Box<Pat>,
        iter: Box<Expr>,
        key_expr: Box<Expr>,
        body_tpl: Box<IrTemplate>,
        emit_anchors: bool,
    },
    Component {
        slot_id: u32,
        path: ExprPath,
        props: Vec<(Ident, Expr)>,
        slots: Vec<(Ident, IrTemplate)>,
        children: Option<Box<IrTemplate>>,
        emit_anchors: bool,
    },
}

struct LowerCtx<'a> {
    raw: Vec<RawIrNode>,
    next_slot: u32,
    next_event_id: &'a mut u32,
    events: Vec<IrEventHandler>,
    attr_checks: Vec<AttrCheck>,
    errors: Vec<syn::Error>,
    in_raw_text: bool,
}

impl<'a> LowerCtx<'a> {
    fn new(in_raw_text: bool, next_event_id: &'a mut u32) -> Self {
        Self {
            raw: Vec::new(),
            next_slot: 0,
            next_event_id,
            events: Vec::new(),
            attr_checks: Vec::new(),
            errors: Vec::new(),
            in_raw_text,
        }
    }

    fn alloc_slot(&mut self) -> u32 {
        let id = self.next_slot;
        self.next_slot += 1;
        id
    }

    fn alloc_event(&mut self, event: String, expr: Expr) -> u32 {
        let id = *self.next_event_id;
        *self.next_event_id += 1;
        self.events.push(IrEventHandler {
            handler_id: id,
            event,
            expr,
        });
        id
    }

    fn push_static(&mut self, s: impl Into<String>) {
        let s = s.into();
        if s.is_empty() {
            return;
        }
        if let Some(RawIrNode::Static(prev)) = self.raw.last_mut() {
            prev.push_str(&s);
        } else {
            self.raw.push(RawIrNode::Static(s));
        }
    }
}

pub fn lower_nodes(nodes: &[Node<ControlFlowNode>]) -> Result<IrTemplate, Vec<syn::Error>> {
    let mut next_event_id = 0u32;
    lower_nodes_with_raw(nodes, false, &mut next_event_id)
}

fn lower_nodes_with_raw(
    nodes: &[Node<ControlFlowNode>],
    in_raw_text: bool,
    next_event_id: &mut u32,
) -> Result<IrTemplate, Vec<syn::Error>> {
    let mut ctx = LowerCtx::new(in_raw_text, next_event_id);
    for node in nodes {
        lower_node(&mut ctx, node);
    }

    if !ctx.errors.is_empty() {
        return Err(ctx.errors);
    }

    let mut static_chunks = Vec::new();
    let mut hasher = Fnv1a32::new();
    let ir_nodes = finalize_raw_nodes(ctx.raw, &mut static_chunks, &mut hasher);

    Ok(IrTemplate {
        template_id: hasher.finish(),
        nodes: ir_nodes,
        static_chunks,
        slot_count: ctx.next_slot,
        events: ctx.events,
        attr_checks: ctx.attr_checks,
    })
}

fn finalize_raw_nodes(
    raw_nodes: Vec<RawIrNode>,
    static_chunks: &mut Vec<String>,
    hasher: &mut Fnv1a32,
) -> Vec<IrNode> {
    let mut ir_nodes = Vec::with_capacity(raw_nodes.len());
    for raw in raw_nodes {
        match raw {
            RawIrNode::Static(s) => {
                hasher.update(b"S:");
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
            RawIrNode::DynamicText {
                slot_id,
                expr,
                emit_anchors,
            } => {
                hasher.update(b"T:");
                hasher.update(&slot_id.to_le_bytes());
                ir_nodes.push(IrNode::DynamicText {
                    slot_id,
                    expr,
                    emit_anchors,
                });
            }
            RawIrNode::DynamicAttr {
                slot_id,
                name,
                expr,
            } => {
                hasher.update(b"A:");
                hasher.update(name.as_bytes());
                hasher.update(&slot_id.to_le_bytes());
                ir_nodes.push(IrNode::DynamicAttr {
                    slot_id,
                    name,
                    expr,
                });
            }
            RawIrNode::DynamicBoolAttr {
                slot_id,
                name,
                expr,
            } => {
                hasher.update(b"B:");
                hasher.update(name.as_bytes());
                hasher.update(&slot_id.to_le_bytes());
                ir_nodes.push(IrNode::DynamicBoolAttr {
                    slot_id,
                    name,
                    expr,
                });
            }
            RawIrNode::AttrSpread { slot_id, expr } => {
                hasher.update(b"P:");
                hasher.update(&slot_id.to_le_bytes());
                ir_nodes.push(IrNode::AttrSpread { slot_id, expr });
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
                hasher.update(b"F:");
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

fn lower_node(ctx: &mut LowerCtx<'_>, node: &Node<ControlFlowNode>) {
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
                let key_str = ka.key.to_string();
                let ident = Ident::new(&key_str, ka.key.span());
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
                match lower_nodes_with_raw(&child_el.children, ctx.in_raw_text, ctx.next_event_id)
                {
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

fn lower_html_element(ctx: &mut LowerCtx<'_>, el: &NodeElement<ControlFlowNode>) {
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
                                });
                            } else {
                                ctx.raw.push(RawIrNode::DynamicAttr {
                                    slot_id,
                                    name: decoded_key,
                                    expr: expr.clone(),
                                });
                            }
                        }
                    },
                }
            }
        }
    }

    if !attr_slot_ids.is_empty() && !ctx.in_raw_text {
        let mut slots = String::new();
        for (idx, id) in attr_slot_ids.iter().enumerate() {
            if idx > 0 {
                slots.push(',');
            }
            slots.push_str(&id.to_string());
        }
        ctx.raw.push(RawIrNode::AttrAnchor { slots });
    }

    ctx.push_static(">");

    let is_void = html_void_elements().contains(tag.as_str());
    if !is_void {
        let enters_rcdata = is_rcdata_or_raw_text_element(&tag);
        let prev_raw = ctx.in_raw_text;
        if enters_rcdata && !el.children.is_empty() {
            ctx.in_raw_text = true;
            let saved_raw = std::mem::take(&mut ctx.raw);
            for child in &el.children {
                lower_node(ctx, child);
            }
            let child_raw = std::mem::replace(&mut ctx.raw, saved_raw);
            ctx.in_raw_text = prev_raw;
            let has_dynamic = child_raw
                .iter()
                .any(|n| !matches!(n, RawIrNode::Static(_)));
            if has_dynamic {
                ctx.raw.push(RawIrNode::RcdataScope(child_raw));
            } else {
                for node in child_raw {
                    if let RawIrNode::Static(s) = node {
                        ctx.push_static(s);
                    }
                }
            }
        } else {
            if enters_rcdata {
                ctx.in_raw_text = true;
            }
            for child in &el.children {
                lower_node(ctx, child);
            }
            ctx.in_raw_text = prev_raw;
        }
        ctx.push_static("</");
        ctx.push_static(&tag);
        ctx.push_static(">");
    }
}

fn block_to_expr(block: &syn::Block) -> Expr {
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

fn escape_html_text(input: &str) -> String {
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

fn escape_html_attr(input: &str) -> String {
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

struct Fnv1a32(u32);

impl Fnv1a32 {
    fn new() -> Self {
        Self(0x811c_9dc5)
    }

    fn update(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= b as u32;
            self.0 = self.0.wrapping_mul(0x0100_0193);
        }
    }

    fn finish(self) -> u32 {
        if self.0 == 0 {
            1
        } else {
            self.0
        }
    }
}

#[allow(dead_code)]
fn _span_anchor(_: Span) {}
