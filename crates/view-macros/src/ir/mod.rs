mod element;
mod finalize;
mod lower;

use proc_macro2::Ident;
use rstml::node::Node;
use syn::{Expr, ExprPath, Pat, Type};

use crate::custom_nodes::ControlFlowNode;
use finalize::{Fnv1a32, finalize_raw_nodes};
use lower::lower_node;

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
        rcdata_raw: bool,
    },
    /// Dynamic string/optional attribute `name={expr}`.
    DynamicAttr {
        slot_id: u32,
        name: String,
        expr: Expr,
        rcdata_raw: bool,
    },
    /// Dynamic boolean attribute `disabled={expr}`.
    DynamicBoolAttr {
        slot_id: u32,
        name: String,
        expr: Expr,
        rcdata_raw: bool,
    },
    /// Attribute spread `..attrs` / `{..attrs}`.
    AttrSpread {
        slot_id: u32,
        expr: Expr,
        rcdata_raw: bool,
    },
    /// Element dynamic-attribute hydration anchor (`data-kx-s="0"` / `data-kx-s="0,1"`).
    AttrAnchor { slots: String },
    /// Scoped DOM event binding attribute (`data-kx-on-{event_name}="{scoped_handler_id}"`).
    EventAttr { event_name: String, handler_id: u32 },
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
    /// Lexical block scope created when an element body contains `@let` bindings.
    Scope(Vec<IrNode>),
    /// Local variable binding `@let pat [: Type] = expr;`.
    Let {
        pat: Box<Pat>,
        ty: Option<Box<Type>>,
        expr: Box<Expr>,
    },
    /// Keyed or unkeyed list `@for pat in iter [key=expr] { ... }` inside `<!--kx:b:N-->...<!--/kx:b:N-->`.
    KeyedFor {
        slot_id: u32,
        pat: Box<Pat>,
        iter: Box<Expr>,
        key_expr: Option<Box<Expr>>,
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

pub(super) enum RawIrNode {
    Static(String),
    RcdataScope(Vec<RawIrNode>),
    DynamicText {
        slot_id: u32,
        expr: Expr,
        emit_anchors: bool,
        rcdata_raw: bool,
    },
    DynamicAttr {
        slot_id: u32,
        name: String,
        expr: Expr,
        rcdata_raw: bool,
    },
    DynamicBoolAttr {
        slot_id: u32,
        name: String,
        expr: Expr,
        rcdata_raw: bool,
    },
    AttrSpread {
        slot_id: u32,
        expr: Expr,
        rcdata_raw: bool,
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
    Scope(Vec<RawIrNode>),
    Let {
        pat: Box<Pat>,
        ty: Option<Box<Type>>,
        expr: Box<Expr>,
    },
    KeyedFor {
        slot_id: u32,
        pat: Box<Pat>,
        iter: Box<Expr>,
        key_expr: Option<Box<Expr>>,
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

pub(super) struct LowerCtx<'a> {
    pub(super) raw: Vec<RawIrNode>,
    pub(super) next_slot: u32,
    pub(super) next_event_id: &'a mut u32,
    pub(super) events: Vec<IrEventHandler>,
    pub(super) attr_checks: Vec<AttrCheck>,
    pub(super) errors: Vec<syn::Error>,
    pub(super) in_raw_text: bool,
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

    pub(super) fn alloc_slot(&mut self) -> u32 {
        let id = self.next_slot;
        self.next_slot += 1;
        id
    }

    pub(super) fn alloc_event(&mut self, event: String, expr: Expr) -> u32 {
        let id = *self.next_event_id;
        *self.next_event_id += 1;
        self.events.push(IrEventHandler {
            handler_id: id,
            event,
            expr,
        });
        id
    }

    pub(super) fn push_static(&mut self, s: impl Into<String>) {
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

pub(super) fn lower_nodes_with_raw(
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
