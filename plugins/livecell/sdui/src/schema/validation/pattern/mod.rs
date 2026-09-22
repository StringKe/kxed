//! HTML `pattern` 属性语义的整串匹配。同一个 pattern 既写进控件属性也在服务端判定，
//! 因此浏览器放行的取值与服务端放行的取值是同一集合。
//! 语法子集见 `docs/` 的 livecell reference；解析不了或超出预算一律判定为不匹配。

mod engine;
mod parse;

/// pattern 与被测文本的长度上限。回溯匹配的代价随两者相乘增长，
/// 超限直接判定不通过而不是耗尽 CPU，属于 fail-closed 的一侧。
const MAX_PATTERN_CHARS: usize = 512;
const MAX_TEXT_CHARS: usize = 4096;
const MAX_STEPS: u32 = 200_000;

#[derive(Clone, Debug)]
pub(super) enum ClassItem {
    Single(char),
    Range(char, char),
    Digit,
    Word,
    Space,
}

#[derive(Clone, Debug)]
pub(super) enum Node {
    Literal(char),
    Any,
    Class {
        negated: bool,
        items: Vec<ClassItem>,
    },
    Group(Vec<Vec<Node>>),
    Repeat {
        node: Box<Node>,
        min: u32,
        max: Option<u32>,
    },
}

/// 整串匹配：pattern 隐含前后锚定，与浏览器对 `pattern` 属性的处理一致。
pub(super) fn matches(pattern: &str, text: &str) -> bool {
    if pattern.chars().count() > MAX_PATTERN_CHARS {
        return false;
    }
    let text: Vec<char> = text.chars().collect();
    if text.len() > MAX_TEXT_CHARS {
        return false;
    }
    let Some(alternatives) = parse::parse(pattern) else {
        return false;
    };
    let mut budget = MAX_STEPS;
    let end = engine::End { len: text.len() };
    alternatives
        .iter()
        .any(|alternative| engine::match_seq(alternative, &text, 0, &end, &mut budget))
}
