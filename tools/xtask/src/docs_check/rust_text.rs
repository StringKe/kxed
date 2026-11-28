//! Rust 源码按行拆成两份文本，行号不变：注释与字符串字面量是给人读的文字，其余是代码本身。
//! 旧名在两边的查法不同，`removed_names` 扫生产源码的前一份，`code_identifiers` 扫后一份与测试源码的前一份。

/// 一次扫描拆出的各份文本，行号都与源文件一致；内联的 `#[cfg(test)] mod .. {` 之后算测试。
pub(super) struct RustText {
    /// 生产部分的注释与字符串字面量，代码换成空格，内联测试模块置空。
    pub(super) prose: String,
    /// 只留内联测试模块里的注释与字符串，之前的生产部分置空。
    pub(super) test_prose: String,
    /// 全部注释与字符串，不区分内联测试模块。
    pub(super) all_prose: String,
    /// 只留代码，注释、字符串与字符字面量换成空格；测试代码照常保留。
    pub(super) code: String,
}

pub(super) fn split(source: &str) -> RustText {
    let mut state = Lexer::Code;
    let mut testing = false;
    let lines: Vec<&str> = source.lines().collect();
    let mut parts: [Vec<String>; 4] = Default::default();
    for (index, line) in lines.iter().enumerate() {
        let next = lines.get(index + 1).map_or("", |next| next.trim_start());
        if line.trim() == "#[cfg(test)]"
            && next.starts_with("mod ")
            && next.trim_end().ends_with('{')
        {
            testing = true;
        }
        let (prose, code) = state.line(line);
        let (production, test) = match testing {
            true => (String::new(), prose.clone()),
            false => (prose.clone(), String::new()),
        };
        for (part, text) in parts.iter_mut().zip([production, test, prose, code]) {
            part.push(text);
        }
    }
    let [prose, test_prose, all_prose, code] = parts.map(|part| part.join("\n"));
    RustText {
        prose,
        test_prose,
        all_prose,
        code,
    }
}

/// [`RustText::prose`]。
#[cfg(test)]
pub(super) fn comments_and_strings(source: &str) -> String {
    split(source).prose
}

/// [`RustText::test_prose`]。
#[cfg(test)]
pub(super) fn inline_test_comments_and_strings(source: &str) -> String {
    split(source).test_prose
}

/// [`RustText::all_prose`]。
#[cfg(test)]
pub(super) fn all_comments_and_strings(source: &str) -> String {
    split(source).all_prose
}

/// [`RustText::code`]。
pub(super) fn code_only(source: &str) -> String {
    split(source).code
}

/// 跨行的状态：块注释与普通字符串可以跨行，原始字符串记下结尾 `#` 的个数。
#[derive(Clone, Copy)]
enum Lexer {
    Code,
    Block,
    Text,
    Raw(usize),
}

impl Lexer {
    /// 一行的（注释与字符串, 代码）。
    fn line(&mut self, line: &str) -> (String, String) {
        let characters: Vec<char> = line.chars().collect();
        let mut prose = String::new();
        let mut program = String::new();
        let mut at = 0;
        while at < characters.len() {
            let character = characters[at];
            let next = characters.get(at + 1).copied();
            match *self {
                Lexer::Block if character == '*' && next == Some('/') => {
                    *self = Lexer::Code;
                    at += 1;
                }
                Lexer::Block => prose.push(character),
                Lexer::Text if character == '\\' => {
                    prose.extend(next);
                    at += 1;
                }
                Lexer::Text if character == '"' => {
                    *self = Lexer::Code;
                    prose.push(' ');
                }
                Lexer::Text => prose.push(character),
                Lexer::Raw(hashes) if character == '"' && closes(&characters[at + 1..], hashes) => {
                    *self = Lexer::Code;
                    prose.push(' ');
                    at += hashes;
                }
                Lexer::Raw(_) => prose.push(character),
                Lexer::Code => at = self.code(&characters, at, &mut prose, &mut program),
            }
            at += 1;
        }
        if matches!(self, Lexer::Text | Lexer::Raw(_) | Lexer::Block) {
            prose.push(' ');
        }
        (prose, program)
    }

    /// 代码里的一个字符：进入注释或字符串时切换状态，两边都留一个空格作分隔；返回最后消耗的位置。
    fn code(
        &mut self,
        characters: &[char],
        at: usize,
        prose: &mut String,
        program: &mut String,
    ) -> usize {
        let character = characters[at];
        let next = characters.get(at + 1).copied();
        match (character, next) {
            ('/', Some('/')) => {
                prose.extend(&characters[at..]);
                program.push(' ');
                characters.len()
            }
            ('/', Some('*')) => {
                *self = Lexer::Block;
                program.push(' ');
                at + 1
            }
            ('"', _) => {
                *self = Lexer::Text;
                prose.push(' ');
                program.push(' ');
                at
            }
            ('r', Some('"' | '#')) if starts_raw_literal(characters, at) => {
                let hashes = characters[at + 1..]
                    .iter()
                    .take_while(|c| **c == '#')
                    .count();
                match characters.get(at + 1 + hashes) {
                    Some('"') => {
                        *self = Lexer::Raw(hashes);
                        prose.push(' ');
                        program.push(' ');
                        at + 1 + hashes
                    }
                    _ => {
                        program.push(character);
                        at
                    }
                }
            }
            ('\'', _) => {
                prose.push(' ');
                program.push(' ');
                char_literal_end(characters, at)
            }
            _ => {
                prose.push(' ');
                program.push(character);
                at
            }
        }
    }
}

fn closes(rest: &[char], hashes: usize) -> bool {
    rest.len() >= hashes && rest[..hashes].iter().all(|c| *c == '#')
}

/// `r` 前面不接标识符，或只接字面量前缀 `b`、`c`（`br#".."#`、`cr".."`）。
fn starts_raw_literal(characters: &[char], at: usize) -> bool {
    match at.checked_sub(1).map(|before| characters[before]) {
        Some('b' | 'c') => !continues_identifier(characters, at - 1),
        _ => !continues_identifier(characters, at),
    }
}

fn continues_identifier(characters: &[char], at: usize) -> bool {
    at > 0 && (characters[at - 1].is_alphanumeric() || characters[at - 1] == '_')
}

/// `'"'`、`'\''` 这类字符字面量跳到结尾的 `'`；生命周期 `'a` 原样跳过一个字符。
fn char_literal_end(characters: &[char], at: usize) -> usize {
    match (
        characters.get(at + 1),
        characters.get(at + 2),
        characters.get(at + 3),
    ) {
        (Some('\\'), Some(_), _) => characters[at + 3..]
            .iter()
            .position(|c| *c == '\'')
            .map_or(at, |offset| at + 3 + offset),
        (Some(_), Some('\''), _) => at + 2,
        _ => at,
    }
}
