//! 数学函数里 number 与 length 相加减时，浏览器不报错，整条声明在计算值阶段按 `unset` 处理（CSS Values 4）。

use std::collections::BTreeSet;
use std::sync::OnceLock;

const TOKENS: &str = include_str!("../../../../crates/livecell/web/src/foundation/tokens.css");
const COMPONENTS: &str =
    include_str!("../../../../crates/livecell/web/src/foundation/tokens-components.css");
const MOTION: &str = include_str!("../../../../crates/livecell/web/src/foundation/motion.css");
const MATH: &[&str] = &["calc", "min", "max", "clamp"];

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Open(String),
    Close,
    Comma,
    Operator(char),
    Atom(String),
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Number,
    Length,
    Other,
}

struct Typed {
    kind: Kind,
    unitless: Option<String>,
}

struct Parser<'a> {
    tokens: Vec<Token>,
    at: usize,
    mixed: Option<String>,
    unitless: &'a BTreeSet<String>,
}

/// 从 token 源文件读出每个声明都是无单位数（`400`、`0.96`、`calc(20 / 12)`）的自定义属性名；
/// 任一声明带单位的名字（如 `--kxed-motion-shift` 在减少动效时写成 `0`）按长度处理。
pub(super) fn unitless_tokens(source: &str) -> BTreeSet<String> {
    let mut unitless = BTreeSet::new();
    let mut dimensioned = BTreeSet::new();
    for line in source.lines() {
        for decl in line.split(';') {
            let Some((name, value)) = decl.split_once(':') else {
                continue;
            };
            let name = name.trim();
            if !name.starts_with("--") {
                continue;
            }
            if is_plain_number(value.trim()) {
                unitless.insert(name.to_owned());
            } else {
                dimensioned.insert(name.to_owned());
            }
        }
    }
    unitless.retain(|name| !dimensioned.contains(name));
    unitless
}

fn is_plain_number(value: &str) -> bool {
    let inner = value
        .strip_prefix("calc(")
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or(value);
    inner.chars().any(|character| character.is_ascii_digit())
        && inner
            .chars()
            .all(|character| character.is_ascii_digit() || " ./+-".contains(character))
}

fn design_unitless() -> &'static BTreeSet<String> {
    static TOKEN_NAMES: OnceLock<BTreeSet<String>> = OnceLock::new();
    TOKEN_NAMES.get_or_init(|| unitless_tokens(&format!("{TOKENS}\n{COMPONENTS}\n{MOTION}")))
}

/// 无单位 token 构成的项与长度或未知类型的项在数学函数里相加减时，返回那个 token 名。
pub(super) fn mixed_unitless(value: &str) -> Option<String> {
    mixed_unitless_in(value, design_unitless())
}

pub(super) fn mixed_unitless_in(value: &str, unitless: &BTreeSet<String>) -> Option<String> {
    let mut parser = Parser {
        tokens: tokenize(value),
        at: 0,
        mixed: None,
        unitless,
    };
    while parser.at < parser.tokens.len() {
        let before = parser.at;
        parser.sum(false);
        if parser.at == before {
            parser.at += 1;
        }
    }
    parser.mixed
}

fn tokenize(value: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut word = String::new();
    let flush = |word: &mut String, tokens: &mut Vec<Token>| {
        if word.is_empty() {
            return;
        }
        let text = std::mem::take(word);
        tokens.push(match text.as_str() {
            "+" => Token::Operator('+'),
            "-" => Token::Operator('-'),
            _ => Token::Atom(text),
        });
    };
    for character in value.chars() {
        match character {
            '(' => {
                let name = std::mem::take(&mut word).to_ascii_lowercase();
                tokens.push(Token::Open(name));
            }
            ')' | ',' | '*' | '/' => {
                flush(&mut word, &mut tokens);
                tokens.push(match character {
                    ')' => Token::Close,
                    ',' => Token::Comma,
                    other => Token::Operator(other),
                });
            }
            _ if character.is_whitespace() => flush(&mut word, &mut tokens),
            _ => word.push(character),
        }
    }
    flush(&mut word, &mut tokens);
    tokens
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn sum(&mut self, math: bool) -> Kind {
        let mut terms = vec![self.product(math)];
        while let Some(Token::Operator('+' | '-')) = self.peek() {
            self.at += 1;
            terms.push(self.product(math));
        }
        if math && self.mixed.is_none() && terms.iter().any(|term| term.kind != Kind::Number) {
            self.mixed = terms
                .iter()
                .filter(|term| term.kind == Kind::Number)
                .find_map(|term| term.unitless.clone());
        }
        combine(terms.iter().map(|term| term.kind))
    }

    fn product(&mut self, math: bool) -> Typed {
        let mut factors = vec![self.factor(math)];
        while let Some(Token::Operator('*' | '/')) = self.peek() {
            self.at += 1;
            factors.push(self.factor(math));
        }
        let kinds = factors.iter().map(|factor| factor.kind);
        let kind = if kinds.clone().any(|kind| kind == Kind::Length) {
            Kind::Length
        } else {
            combine(kinds)
        };
        let unitless = factors.into_iter().find_map(|factor| factor.unitless);
        Typed { kind, unitless }
    }

    fn factor(&mut self, math: bool) -> Typed {
        let Some(token) = self.peek().cloned() else {
            return other();
        };
        self.at += 1;
        match token {
            Token::Atom(word) => Typed {
                kind: atom_kind(&word),
                unitless: None,
            },
            Token::Open(name) if name == "var" => self.variable(),
            Token::Open(name) => {
                let inner = MATH.contains(&name.as_str()) || (math && name.is_empty());
                let kind = self.arguments(inner);
                Typed {
                    kind: if inner { kind } else { Kind::Other },
                    unitless: None,
                }
            }
            _ => {
                self.at -= 1;
                other()
            }
        }
    }

    fn variable(&mut self) -> Typed {
        let name = match self.peek() {
            Some(Token::Atom(name)) => name.clone(),
            _ => String::new(),
        };
        self.skip_to_close();
        if self.unitless.contains(&name) {
            Typed {
                kind: Kind::Number,
                unitless: Some(name),
            }
        } else {
            other()
        }
    }

    fn arguments(&mut self, math: bool) -> Kind {
        let mut kinds = Vec::new();
        loop {
            match self.peek() {
                None => break,
                Some(Token::Close) => {
                    self.at += 1;
                    break;
                }
                Some(Token::Comma | Token::Operator(_)) => self.at += 1,
                Some(_) => kinds.push(self.sum(math)),
            }
        }
        combine(kinds.into_iter())
    }

    fn skip_to_close(&mut self) {
        let mut depth = 0_usize;
        while let Some(token) = self.peek().cloned() {
            self.at += 1;
            match token {
                Token::Open(_) => depth += 1,
                Token::Close if depth == 0 => return,
                Token::Close => depth -= 1,
                _ => {}
            }
        }
    }
}

fn other() -> Typed {
    Typed {
        kind: Kind::Other,
        unitless: None,
    }
}

fn combine(mut kinds: impl Iterator<Item = Kind>) -> Kind {
    let Some(first) = kinds.next() else {
        return Kind::Other;
    };
    kinds.fold(
        first,
        |left, right| if left == right { left } else { Kind::Other },
    )
}

fn atom_kind(word: &str) -> Kind {
    if word.parse::<f64>().is_ok() {
        return Kind::Number;
    }
    let digits = word
        .trim_start_matches(['+', '-'])
        .trim_start_matches(|character: char| character.is_ascii_digit() || character == '.');
    let has_number = digits.len() < word.trim_start_matches(['+', '-']).len();
    if has_number
        && (digits == "%"
            || digits
                .chars()
                .all(|character| character.is_ascii_alphabetic()))
    {
        Kind::Length
    } else {
        Kind::Other
    }
}
