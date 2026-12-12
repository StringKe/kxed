use proc_macro2::TokenStream;
use quote::ToTokens;
use rstml::node::{CustomNode, Node};
use rstml::recoverable::{ParseRecoverable, RecoverableContext};
use rstml::{Parser, ParserConfig};
use syn::parse::ParseStream;
use syn::{Expr, Ident, Pat, Token, Type, braced};

use crate::elements_map::html_void_elements;
use crate::preprocess::preprocess_tokens;

pub fn make_parser_config() -> ParserConfig<ControlFlowNode> {
    ParserConfig::new()
        .always_self_closed_elements(html_void_elements())
        .recover_block(true)
        .custom_node::<ControlFlowNode>()
}

/// A single arm inside `@match expr { pat [if guard] => { <view> }, ... }`.
#[derive(Clone, Debug)]
pub struct MatchArmNode {
    pub pat: Pat,
    pub guard: Option<Expr>,
    pub body_nodes: Vec<Node<ControlFlowNode>>,
}

/// First-class control flow and local binding nodes (`@if`, `@for`, `@match`, `@let`) parsed via `rstml::CustomNode`.
#[derive(Clone, Debug)]
pub enum ControlFlowNode {
    If {
        cond: Expr,
        then_nodes: Vec<Node<ControlFlowNode>>,
        else_nodes: Option<Vec<Node<ControlFlowNode>>>,
    },
    For {
        pat: Box<Pat>,
        iter: Box<Expr>,
        key_expr: Option<Box<Expr>>,
        body_nodes: Vec<Node<ControlFlowNode>>,
    },
    Match {
        scrutinee: Expr,
        arms: Vec<MatchArmNode>,
    },
    Let {
        pat: Box<Pat>,
        ty: Option<Box<Type>>,
        expr: Box<Expr>,
    },
}

impl ToTokens for ControlFlowNode {
    fn to_tokens(&self, _tokens: &mut TokenStream) {}
}

impl CustomNode for ControlFlowNode {
    fn peek_element(input: ParseStream) -> bool {
        if !input.peek(Token![@]) {
            return false;
        }
        let fork = input.fork();
        let _ = fork.parse::<Token![@]>();
        fork.peek(Token![if])
            || fork.peek(Token![for])
            || fork.peek(Token![match])
            || fork.peek(Token![let])
    }
}

fn extract_braced_tokens(input: ParseStream) -> syn::Result<TokenStream> {
    let content;
    let _brace = braced!(content in input);
    content.parse()
}

fn parse_braced_view(
    parser: &mut RecoverableContext,
    input: ParseStream,
) -> Option<Vec<Node<ControlFlowNode>>> {
    let raw_tokens = match extract_braced_tokens(input) {
        Ok(ts) => ts,
        Err(err) => {
            parser.push_diagnostic(err);
            return None;
        }
    };
    let normalized = preprocess_tokens(raw_tokens);
    let (nodes, diags) = Parser::new(make_parser_config())
        .parse_recoverable(normalized)
        .split_vec();
    for d in diags {
        parser.push_diagnostic(d);
    }
    Some(nodes)
}

fn parse_if_tail(parser: &mut RecoverableContext, input: ParseStream) -> Option<ControlFlowNode> {
    let cond = match Expr::parse_without_eager_brace(input) {
        Ok(c) => c,
        Err(err) => {
            parser.push_diagnostic(err);
            return None;
        }
    };
    let then_nodes = parse_braced_view(parser, input)?;
    let else_nodes = if input.peek(Token![else]) {
        let _else = parser.parse_simple::<Token![else]>(input)?;
        if input.peek(Token![if]) {
            let _if2 = parser.parse_simple::<Token![if]>(input)?;
            let nested = parse_if_tail(parser, input)?;
            Some(vec![Node::Custom(nested)])
        } else {
            Some(parse_braced_view(parser, input)?)
        }
    } else {
        None
    };
    Some(ControlFlowNode::If {
        cond,
        then_nodes,
        else_nodes,
    })
}

fn parse_match_arms(
    parser: &mut RecoverableContext,
    input: ParseStream,
) -> syn::Result<Vec<MatchArmNode>> {
    let content;
    let _brace = braced!(content in input);
    let mut arms = Vec::new();
    while !content.is_empty() {
        let pat = Pat::parse_multi_with_leading_vert(&content)?;
        let guard = if content.peek(Token![if]) {
            let _if: Token![if] = content.parse()?;
            Some(content.parse::<Expr>()?)
        } else {
            None
        };
        let _arrow: Token![=>] = content.parse()?;
        let body_nodes = parse_braced_view(parser, &content).unwrap_or_default();
        if content.peek(Token![,]) {
            let _comma: Token![,] = content.parse()?;
        }
        arms.push(MatchArmNode {
            pat,
            guard,
            body_nodes,
        });
    }
    Ok(arms)
}

impl ParseRecoverable for ControlFlowNode {
    fn parse_recoverable(parser: &mut RecoverableContext, input: ParseStream) -> Option<Self> {
        let _at = parser.parse_simple::<Token![@]>(input)?;
        if input.peek(Token![if]) {
            let _if = parser.parse_simple::<Token![if]>(input)?;
            parse_if_tail(parser, input)
        } else if input.peek(Token![for]) {
            let _for = parser.parse_simple::<Token![for]>(input)?;
            let pat = match Pat::parse_multi_with_leading_vert(input) {
                Ok(p) => p,
                Err(err) => {
                    parser.push_diagnostic(err);
                    return None;
                }
            };
            let _in = parser.parse_simple::<Token![in]>(input)?;
            let iter = match Expr::parse_without_eager_brace(input) {
                Ok(e) => e,
                Err(err) => {
                    parser.push_diagnostic(err);
                    return None;
                }
            };
            let key_expr = if input.peek(syn::token::Brace) {
                None
            } else {
                let key_kw: Ident = parser.parse_simple(input)?;
                if key_kw != "key" {
                    parser.push_diagnostic(syn::Error::new(
                        key_kw.span(),
                        "expected `key=<expr>` or `{ ... }` after iterator in `@for`",
                    ));
                    return None;
                }
                let _eq = parser.parse_simple::<Token![=]>(input)?;
                let expr = match Expr::parse_without_eager_brace(input) {
                    Ok(e) => e,
                    Err(err) => {
                        parser.push_diagnostic(err);
                        return None;
                    }
                };
                Some(Box::new(expr))
            };
            let body_nodes = parse_braced_view(parser, input)?;
            Some(ControlFlowNode::For {
                pat: Box::new(pat),
                iter: Box::new(iter),
                key_expr,
                body_nodes,
            })
        } else if input.peek(Token![let]) {
            let _let = parser.parse_simple::<Token![let]>(input)?;
            let pat = match Pat::parse_single(input) {
                Ok(p) => p,
                Err(err) => {
                    parser.push_diagnostic(err);
                    return None;
                }
            };
            let ty = if input.peek(Token![:]) {
                let _colon = parser.parse_simple::<Token![:]>(input)?;
                match input.parse::<Type>() {
                    Ok(t) => Some(Box::new(t)),
                    Err(err) => {
                        parser.push_diagnostic(err);
                        return None;
                    }
                }
            } else {
                None
            };
            let _eq = parser.parse_simple::<Token![=]>(input)?;
            let expr = match input.parse::<Expr>() {
                Ok(e) => e,
                Err(err) => {
                    parser.push_diagnostic(err);
                    return None;
                }
            };
            let _semi = parser.parse_simple::<Token![;]>(input)?;
            Some(ControlFlowNode::Let {
                pat: Box::new(pat),
                ty,
                expr: Box::new(expr),
            })
        } else if input.peek(Token![match]) {
            let _match = parser.parse_simple::<Token![match]>(input)?;
            let scrutinee = match Expr::parse_without_eager_brace(input) {
                Ok(e) => e,
                Err(err) => {
                    parser.push_diagnostic(err);
                    return None;
                }
            };
            match parse_match_arms(parser, input) {
                Ok(arms) => Some(ControlFlowNode::Match { scrutinee, arms }),
                Err(err) => {
                    parser.push_diagnostic(err);
                    None
                }
            }
        } else {
            None
        }
    }
}
