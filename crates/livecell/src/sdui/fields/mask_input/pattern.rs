//! mask 语法：`9` 数字、`a` 字母、`*` 任意非控制字符，`\` 让下一个字符成为字面量，其余字符都是字面量。
//! 浏览器插件 `web/src/components/input/pin-mask.ts` 按同一语法格式化，服务端这里只接受完整匹配。

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Digit,
    Letter,
    Any,
}

impl Slot {
    fn accepts(self, character: char) -> bool {
        match self {
            Self::Digit => character.is_ascii_digit(),
            Self::Letter => character.is_ascii_alphabetic(),
            Self::Any => !character.is_control(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token {
    Slot(Slot),
    Literal(char),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Mask {
    tokens: Vec<Token>,
}

impl Mask {
    pub(super) fn parse(pattern: &str) -> Self {
        let mut tokens = Vec::new();
        let mut characters = pattern.chars();
        while let Some(character) = characters.next() {
            tokens.push(match character {
                '9' => Token::Slot(Slot::Digit),
                'a' => Token::Slot(Slot::Letter),
                '*' => Token::Slot(Slot::Any),
                '\\' => Token::Literal(characters.next().unwrap_or('\\')),
                other => Token::Literal(other),
            });
        }
        Self { tokens }
    }

    /// 完整格式化后的字符数。
    pub(super) fn width(&self) -> usize {
        self.tokens.len()
    }

    #[cfg(test)]
    pub(super) fn slot_count(&self) -> usize {
        self.slots().count()
    }

    pub(super) fn numeric(&self) -> bool {
        let mut slots = self.slots().peekable();
        slots.peek().is_some() && slots.all(|slot| slot == Slot::Digit)
    }

    /// 槽位写成 `fill` 的展示串，用作缺省 placeholder。
    pub(super) fn placeholder(&self, fill: char) -> String {
        self.tokens
            .iter()
            .map(|token| match token {
                Token::Slot(_) => fill,
                Token::Literal(literal) => *literal,
            })
            .collect()
    }

    /// 取出槽位字符：整串按完整格式匹配，或整串就是恰好填满全部槽位的原值，其余一律不接受。
    pub(super) fn raw(&self, text: &str) -> Option<String> {
        let characters: Vec<char> = text.chars().collect();
        self.match_formatted(&characters)
            .or_else(|| self.match_raw(&characters))
    }

    /// 按槽位依次填入原值。字面量只在其后还有槽位被填时输出，全部槽位填满后补上结尾字面量。
    pub(super) fn format(&self, raw: &str) -> String {
        let mut input = raw.chars();
        let mut output = String::new();
        let mut pending = String::new();
        for token in &self.tokens {
            match token {
                Token::Literal(literal) => pending.push(*literal),
                Token::Slot(_) => {
                    let Some(character) = input.next() else {
                        return output;
                    };
                    output.push_str(&pending);
                    pending.clear();
                    output.push(character);
                }
            }
        }
        output + &pending
    }

    fn slots(&self) -> impl Iterator<Item = Slot> + '_ {
        self.tokens.iter().filter_map(|token| match token {
            Token::Slot(slot) => Some(*slot),
            Token::Literal(_) => None,
        })
    }

    fn match_formatted(&self, characters: &[char]) -> Option<String> {
        if characters.len() != self.tokens.len() {
            return None;
        }
        let mut raw = String::new();
        for (token, &character) in self.tokens.iter().zip(characters) {
            match token {
                Token::Literal(literal) if *literal == character => {}
                Token::Slot(slot) if slot.accepts(character) => raw.push(character),
                _ => return None,
            }
        }
        Some(raw)
    }

    fn match_raw(&self, characters: &[char]) -> Option<String> {
        let slots: Vec<Slot> = self.slots().collect();
        let fits = characters.len() == slots.len()
            && slots
                .iter()
                .zip(characters)
                .all(|(slot, &character)| slot.accepts(character));
        fits.then(|| characters.iter().collect())
    }
}
