//! pattern 语法子集的递归下降解析。支持字面量、`.`、字符类、转义类、分组、
//! 选择与量词；遇到 lookaround、反向引用这类未支持语法返回 None，由调用方判不通过。

use super::{ClassItem, Node};

pub(super) fn parse(pattern: &str) -> Option<Vec<Vec<Node>>> {
    let mut parser = Parser {
        chars: pattern.chars().collect(),
        pos: 0,
    };
    let alternatives = parser.alternation()?;
    (parser.pos == parser.chars.len()).then_some(alternatives)
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let character = self.peek()?;
        self.pos += 1;
        Some(character)
    }

    fn eat(&mut self, expected: char) -> bool {
        if self.peek() == Some(expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn alternation(&mut self) -> Option<Vec<Vec<Node>>> {
        let mut alternatives = vec![self.sequence()?];
        while self.eat('|') {
            alternatives.push(self.sequence()?);
        }
        Some(alternatives)
    }

    fn sequence(&mut self) -> Option<Vec<Node>> {
        let mut nodes = Vec::new();
        while let Some(character) = self.peek() {
            if character == '|' || character == ')' {
                break;
            }
            let atom = self.atom()?;
            nodes.push(self.quantifier(atom)?);
        }
        Some(nodes)
    }

    fn atom(&mut self) -> Option<Node> {
        match self.bump()? {
            '(' => self.group(),
            '[' => self.class(),
            '.' => Some(Node::Any),
            '\\' => self.escape(),
            // 整串匹配下锚点是零宽恒真，用一个只有空分支的组表示。
            '^' | '$' => Some(Node::Group(vec![Vec::new()])),
            '*' | '+' | '?' | '{' => None,
            character => Some(Node::Literal(character)),
        }
    }

    fn group(&mut self) -> Option<Node> {
        if self.peek() == Some('?') {
            if self.chars.get(self.pos + 1) != Some(&':') {
                return None;
            }
            self.pos += 2;
        }
        let alternatives = self.alternation()?;
        self.eat(')').then_some(Node::Group(alternatives))
    }

    fn class(&mut self) -> Option<Node> {
        let negated = self.eat('^');
        let mut items = Vec::new();
        loop {
            let character = self.bump()?;
            if character == ']' {
                break;
            }
            let item = if character == '\\' {
                self.class_escape()?
            } else if self.peek() == Some('-') && self.chars.get(self.pos + 1) != Some(&']') {
                self.pos += 1;
                let end = self.bump()?;
                let end = if end == '\\' {
                    self.class_literal()?
                } else {
                    end
                };
                (character <= end).then_some(ClassItem::Range(character, end))?
            } else {
                ClassItem::Single(character)
            };
            items.push(item);
        }
        (!items.is_empty()).then_some(Node::Class { negated, items })
    }

    fn class_escape(&mut self) -> Option<ClassItem> {
        match self.peek()? {
            'd' => self.consume(ClassItem::Digit),
            'w' => self.consume(ClassItem::Word),
            's' => self.consume(ClassItem::Space),
            _ => self.class_literal().map(ClassItem::Single),
        }
    }

    fn consume(&mut self, item: ClassItem) -> Option<ClassItem> {
        self.pos += 1;
        Some(item)
    }

    fn class_literal(&mut self) -> Option<char> {
        match self.bump()? {
            'n' => Some('\n'),
            't' => Some('\t'),
            'r' => Some('\r'),
            'x' => self.hex(2),
            character if character.is_ascii_alphanumeric() => None,
            character => Some(character),
        }
    }

    fn escape(&mut self) -> Option<Node> {
        let class = |negated: bool, item: ClassItem| -> Option<Node> {
            Some(Node::Class {
                negated,
                items: vec![item],
            })
        };
        match self.bump()? {
            'd' => class(false, ClassItem::Digit),
            'D' => class(true, ClassItem::Digit),
            'w' => class(false, ClassItem::Word),
            'W' => class(true, ClassItem::Word),
            's' => class(false, ClassItem::Space),
            'S' => class(true, ClassItem::Space),
            'n' => Some(Node::Literal('\n')),
            't' => Some(Node::Literal('\t')),
            'r' => Some(Node::Literal('\r')),
            'x' => self.hex(2).map(Node::Literal),
            character if character.is_ascii_alphanumeric() => None,
            character => Some(Node::Literal(character)),
        }
    }

    fn hex(&mut self, digits: usize) -> Option<char> {
        let mut code = 0_u32;
        for _ in 0..digits {
            code = code * 16 + self.bump()?.to_digit(16)?;
        }
        char::from_u32(code)
    }

    fn quantifier(&mut self, atom: Node) -> Option<Node> {
        let (min, max) = match self.peek() {
            Some('*') => self.take_bounds(0, None),
            Some('+') => self.take_bounds(1, None),
            Some('?') => self.take_bounds(0, Some(1)),
            Some('{') => self.braces()?,
            _ => return Some(atom),
        };
        if max.is_some_and(|max| max < min) {
            return None;
        }
        // 贪婪与懒惰在整串匹配下接受的集合相同，`?` 后缀读掉即可。
        self.eat('?');
        Some(Node::Repeat {
            node: Box::new(atom),
            min,
            max,
        })
    }

    fn take_bounds(&mut self, min: u32, max: Option<u32>) -> (u32, Option<u32>) {
        self.pos += 1;
        (min, max)
    }

    fn braces(&mut self) -> Option<(u32, Option<u32>)> {
        self.pos += 1;
        let min = self.number()?;
        if self.eat('}') {
            return Some((min, Some(min)));
        }
        if !self.eat(',') {
            return None;
        }
        if self.eat('}') {
            return Some((min, None));
        }
        let max = self.number()?;
        self.eat('}').then_some((min, Some(max)))
    }

    fn number(&mut self) -> Option<u32> {
        let start = self.pos;
        while self
            .peek()
            .is_some_and(|character| character.is_ascii_digit())
        {
            self.pos += 1;
        }
        if self.pos == start {
            return None;
        }
        self.chars[start..self.pos]
            .iter()
            .collect::<String>()
            .parse()
            .ok()
    }
}
