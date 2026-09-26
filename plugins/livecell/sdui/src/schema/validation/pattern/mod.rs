//! HTML `pattern` 属性语义的整串匹配，控件属性与服务端判定共用同一 pattern，放行集合一致。
//! `parse` 只接受浏览器 `v` 模式也合法的子集，匹配交给 `regex` 的有限自动机，
//! 耗时随文本线性增长且不在栈上递归；语法子集见 `docs/SDUI.md`。

mod parse;
mod translate;

use regex::RegexBuilder;

/// pattern 与被测文本的长度上限，以及编译后自动机的体积上限。匹配耗时正比于
/// 自动机体积乘文本长度，三者任一超限都直接判不通过，属于 fail-closed 的一侧。
const MAX_PATTERN_CHARS: usize = 512;
const MAX_TEXT_CHARS: usize = 4096;
const MAX_PROGRAM_BYTES: usize = 256 * 1024;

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
    if pattern.chars().count() > MAX_PATTERN_CHARS || text.chars().count() > MAX_TEXT_CHARS {
        return false;
    }
    let Some(alternatives) = parse::parse(pattern) else {
        return false;
    };
    let source = format!("\\A(?:{})\\z", translate::alternation(&alternatives));
    RegexBuilder::new(&source)
        .size_limit(MAX_PROGRAM_BYTES)
        .build()
        .is_ok_and(|regex| regex.is_match(text))
}
