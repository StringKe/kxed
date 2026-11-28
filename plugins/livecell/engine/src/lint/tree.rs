//! 把渲染好的 HTML 交给 html5ever 的 tokenizer，只建规则判断用的元素树，不做规范里的纠错重排。

use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{
    BufferQueue, CharacterTokens, EndTag, StartTag, TagToken, Token, TokenSink, TokenSinkResult,
    Tokenizer, TokenizerOpts,
};
use std::cell::RefCell;
use std::ops::Range;

const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];
const SNIPPET_BYTES: usize = 160;
pub(super) const TEXT: &str = "#text";

#[derive(Default)]
pub(super) struct Node {
    pub(super) tag: String,
    pub(super) attrs: Vec<(String, String)>,
    pub(super) parent: usize,
    pub(super) end: usize,
    pub(super) snippet: String,
}

/// 节点按文档顺序排列，下标 0 是合成的根；元素的后代是 `i + 1..end`。
#[derive(Default)]
pub(super) struct Doc {
    nodes: Vec<Node>,
}

impl Doc {
    pub(super) fn parse(html: &str) -> Self {
        let tokenizer = Tokenizer::new(Sink::default(), TokenizerOpts::default());
        let input = BufferQueue::default();
        input.push_back(StrTendril::from_slice(html));
        let _ = tokenizer.feed(&input);
        tokenizer.end();
        let mut doc = tokenizer.sink.0.take().finish();
        doc.nodes[0].end = doc.nodes.len();
        doc
    }

    pub(super) fn elements(&self) -> impl Iterator<Item = usize> + '_ {
        (1..self.nodes.len()).filter(|&i| self.nodes[i].tag != TEXT)
    }

    pub(super) fn tag(&self, i: usize) -> &str {
        &self.nodes[i].tag
    }

    pub(super) fn snippet(&self, i: usize) -> &str {
        &self.nodes[i].snippet
    }

    pub(super) fn attr(&self, i: usize, name: &str) -> Option<&str> {
        let attrs = &self.nodes[i].attrs;
        attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub(super) fn has_class(&self, i: usize, class: &str) -> bool {
        self.attr(i, "class")
            .is_some_and(|value| value.split_whitespace().any(|item| item == class))
    }

    pub(super) fn descendants(&self, i: usize) -> Range<usize> {
        i + 1..self.nodes[i].end
    }

    pub(super) fn ancestors(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(self.nodes[i].parent), |&p| Some(self.nodes[p].parent))
            .take_while(|&p| p != 0)
    }

    pub(super) fn is_overlay(&self, i: usize) -> bool {
        self.tag(i) == "template"
            || self.has_class(i, "kxed-modal")
            || self.has_class(i, "kxed-drawer")
    }

    /// 弹窗、抽屉与 `<template>` 的内容和页面主体分开判断，返回最近的这类祖先，没有则是根 0。
    pub(super) fn scope(&self, i: usize) -> usize {
        self.ancestors(i).find(|&a| self.is_overlay(a)).unwrap_or(0)
    }

    pub(super) fn hidden(&self, i: usize) -> bool {
        std::iter::once(i).chain(self.ancestors(i)).any(|n| {
            self.attr(n, "hidden").is_some() || self.attr(n, "aria-hidden") == Some("true")
        })
    }
}

#[derive(Default)]
struct Builder {
    nodes: Vec<Node>,
    stack: Vec<usize>,
}

impl Builder {
    fn top(&self) -> usize {
        self.stack.last().copied().unwrap_or(0)
    }

    fn push(&mut self, node: Node) -> usize {
        if self.nodes.is_empty() {
            self.nodes.push(Node::default());
        }
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    fn close_to(&mut self, depth: usize) {
        let end = self.nodes.len();
        for index in self.stack.drain(depth..) {
            self.nodes[index].end = end;
        }
    }

    fn finish(mut self) -> Doc {
        if self.nodes.is_empty() {
            self.nodes.push(Node::default());
        }
        self.close_to(0);
        Doc { nodes: self.nodes }
    }
}

#[derive(Default)]
struct Sink(RefCell<Builder>);

impl TokenSink for Sink {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        let mut builder = self.0.borrow_mut();
        match token {
            TagToken(tag) if tag.kind == StartTag => {
                let name = tag.name.to_string();
                let attrs: Vec<(String, String)> = tag
                    .attrs
                    .iter()
                    .map(|attr| (attr.name.local.to_string(), attr.value.to_string()))
                    .collect();
                let parent = builder.top();
                let snippet = render_snippet(&name, &attrs);
                let index = builder.push(Node {
                    tag: name.clone(),
                    attrs,
                    parent,
                    end: 0,
                    snippet,
                });
                if tag.self_closing || VOID.contains(&name.as_str()) {
                    builder.nodes[index].end = index + 1;
                    return TokenSinkResult::Continue;
                }
                builder.stack.push(index);
                match name.as_str() {
                    "script" => TokenSinkResult::RawData(RawKind::ScriptData),
                    "style" => TokenSinkResult::RawData(RawKind::Rawtext),
                    "textarea" | "title" => TokenSinkResult::RawData(RawKind::Rcdata),
                    _ => TokenSinkResult::Continue,
                }
            }
            TagToken(tag) if tag.kind == EndTag => {
                let name = tag.name.to_string();
                let depth = builder
                    .stack
                    .iter()
                    .rposition(|&i| builder.nodes[i].tag == name);
                if let Some(depth) = depth {
                    builder.close_to(depth);
                }
                TokenSinkResult::Continue
            }
            CharacterTokens(text) if text.chars().any(|c| !c.is_whitespace()) => {
                let parent = builder.top();
                let raw = builder
                    .nodes
                    .get(parent)
                    .is_some_and(|node| matches!(node.tag.as_str(), "script" | "style"));
                if !raw {
                    let index = builder.push(Node {
                        tag: TEXT.to_string(),
                        parent,
                        ..Node::default()
                    });
                    builder.nodes[index].end = index + 1;
                }
                TokenSinkResult::Continue
            }
            _ => TokenSinkResult::Continue,
        }
    }
}

fn render_snippet(tag: &str, attrs: &[(String, String)]) -> String {
    let mut out = format!("<{tag}");
    for (key, value) in attrs {
        out.push_str(&format!(" {key}=\"{value}\""));
        if out.len() > SNIPPET_BYTES {
            let mut cut = SNIPPET_BYTES;
            while !out.is_char_boundary(cut) {
                cut -= 1;
            }
            out.truncate(cut);
            out.push_str("...");
            return out;
        }
    }
    out.push('>');
    out
}
