//! 回溯匹配。续延写成 trait object 而不是闭包，量词与分组因此能共用同一条回溯路径。
//! 单字符量词走迭代，只有分组量词才递归，长文本上的栈深度因此与文本长度无关。

use super::{ClassItem, Node, MAX_STEPS};

pub(super) trait Cont {
    fn call(&self, pos: usize, budget: &mut u32) -> bool;
}

pub(super) struct End {
    pub len: usize,
}

impl Cont for End {
    fn call(&self, pos: usize, _budget: &mut u32) -> bool {
        pos == self.len
    }
}

struct Seq<'a> {
    nodes: &'a [Node],
    text: &'a [char],
    next: &'a dyn Cont,
}

impl Cont for Seq<'_> {
    fn call(&self, pos: usize, budget: &mut u32) -> bool {
        match_seq(self.nodes, self.text, pos, self.next, budget)
    }
}

struct RepeatCont<'a> {
    node: &'a Node,
    min: u32,
    max: Option<u32>,
    count: u32,
    text: &'a [char],
    next: &'a dyn Cont,
    from: usize,
}

impl Cont for RepeatCont<'_> {
    fn call(&self, pos: usize, budget: &mut u32) -> bool {
        // 分组匹配空串时继续重复只会原地打转，min 已满足就交给续延。
        if pos == self.from {
            return self.count >= self.min && self.next.call(pos, budget);
        }
        match_group_repeat(
            self.node, self.min, self.max, self.count, self.text, pos, self.next, budget,
        )
    }
}

pub(super) fn match_seq(
    nodes: &[Node],
    text: &[char],
    pos: usize,
    next: &dyn Cont,
    budget: &mut u32,
) -> bool {
    if *budget == 0 {
        return false;
    }
    *budget -= 1;
    let Some((first, rest)) = nodes.split_first() else {
        return next.call(pos, budget);
    };
    let tail = Seq {
        nodes: rest,
        text,
        next,
    };
    match_node(first, text, pos, &tail, budget)
}

fn match_node(node: &Node, text: &[char], pos: usize, next: &dyn Cont, budget: &mut u32) -> bool {
    match node {
        Node::Group(alternatives) => alternatives
            .iter()
            .any(|alternative| match_seq(alternative, text, pos, next, budget)),
        Node::Repeat { node, min, max } => match_repeat(node, *min, *max, text, pos, next, budget),
        node => single_matches(node, text, pos) && next.call(pos + 1, budget),
    }
}

fn match_repeat(
    node: &Node,
    min: u32,
    max: Option<u32>,
    text: &[char],
    pos: usize,
    next: &dyn Cont,
    budget: &mut u32,
) -> bool {
    if is_single(node) {
        return match_single_repeat(node, min, max, text, pos, next, budget);
    }
    match_group_repeat(node, min, max, 0, text, pos, next, budget)
}

/// 单字符量词：先贪婪吃满，再逐个吐回。回溯不进递归，因此 `[A-Za-z]+` 匹配长文本时栈深度恒定。
fn match_single_repeat(
    node: &Node,
    min: u32,
    max: Option<u32>,
    text: &[char],
    pos: usize,
    next: &dyn Cont,
    budget: &mut u32,
) -> bool {
    let mut end = pos;
    let mut count = 0_u32;
    while under(max, count) && single_matches(node, text, end) {
        end += 1;
        count += 1;
    }
    loop {
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        if count >= min && next.call(end, budget) {
            return true;
        }
        if count == 0 {
            return false;
        }
        count -= 1;
        end -= 1;
    }
}

#[allow(clippy::too_many_arguments)]
fn match_group_repeat(
    node: &Node,
    min: u32,
    max: Option<u32>,
    count: u32,
    text: &[char],
    pos: usize,
    next: &dyn Cont,
    budget: &mut u32,
) -> bool {
    if *budget == 0 {
        return false;
    }
    *budget -= 1;
    if under(max, count) {
        let cont = RepeatCont {
            node,
            min,
            max,
            count: count + 1,
            text,
            next,
            from: pos,
        };
        if match_node(node, text, pos, &cont, budget) {
            return true;
        }
    }
    count >= min && next.call(pos, budget)
}

fn under(max: Option<u32>, count: u32) -> bool {
    match max {
        Some(max) => count < max,
        None => count < MAX_STEPS,
    }
}

fn is_single(node: &Node) -> bool {
    matches!(node, Node::Literal(_) | Node::Any | Node::Class { .. })
}

fn single_matches(node: &Node, text: &[char], pos: usize) -> bool {
    let Some(&character) = text.get(pos) else {
        return false;
    };
    match node {
        Node::Literal(expected) => character == *expected,
        Node::Any => character != '\n',
        Node::Class { negated, items } => {
            items.iter().any(|item| class_matches(item, character)) != *negated
        }
        _ => false,
    }
}

fn class_matches(item: &ClassItem, character: char) -> bool {
    match item {
        ClassItem::Single(expected) => character == *expected,
        ClassItem::Range(start, end) => character >= *start && character <= *end,
        ClassItem::Digit => character.is_ascii_digit(),
        ClassItem::Word => character.is_ascii_alphanumeric() || character == '_',
        ClassItem::Space => character.is_whitespace(),
    }
}
