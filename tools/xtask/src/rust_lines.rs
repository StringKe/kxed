#[derive(Default)]
pub(crate) struct RustLines {
    lexer: Lexer,
    test_depth: Option<usize>,
}

impl RustLines {
    pub(crate) fn split(&mut self, line: &str) -> (String, String, bool) {
        let (prose, code) = self.lexer.line(line);
        let testing = self.test_item(code.trim());
        (prose, code, testing)
    }

    fn test_item(&mut self, code: &str) -> bool {
        if self.test_depth.is_none() {
            if !test_attribute(code) {
                return false;
            }
            self.test_depth = Some(0);
        }
        if code.starts_with("#[") && code.ends_with(']') {
            return true;
        }
        let mut depth = self.test_depth.unwrap_or_default();
        for byte in code.bytes() {
            match byte {
                b'{' => depth += 1,
                b'}' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        self.test_depth =
            (depth > 0 || !(code.contains('}') || code.ends_with(';'))).then_some(depth);
        true
    }
}

fn test_attribute(code: &str) -> bool {
    let Some(cfg) = code
        .strip_prefix("#[cfg(")
        .and_then(|cfg| cfg.split_once(")]").map(|(condition, _)| condition))
    else {
        return false;
    };
    if cfg.trim() == "test" {
        return true;
    }
    let Some(all) = cfg
        .strip_prefix("all(")
        .and_then(|args| args.strip_suffix(')'))
    else {
        return false;
    };
    let mut depth = 0usize;
    all.split(',').any(|part| {
        let required = depth == 0 && part.trim() == "test";
        for byte in part.bytes() {
            match byte {
                b'(' => depth += 1,
                b')' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        required
    })
}

/// 跨行的状态：块注释与普通字符串可以跨行，原始字符串记下结尾 `#` 的个数。
#[derive(Default, Clone, Copy)]
enum Lexer {
    #[default]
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
