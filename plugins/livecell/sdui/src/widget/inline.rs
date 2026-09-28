//! 行内小组件：键盘按键 `Kbd` 与搜索词高亮 `Highlight`。两者只产出短语级元素，
//! 可以放进表格单元格、infolist 值或任意 `Html` 里。

use super::display_style;
use crate::schema::{Closure, ClosureCtx, IntoClosure, SchemaComponent};
use crate::{Html, HtmlKbd, HtmlMark, ToHtml};

/// 键盘按键或组合键。组合键按 HTML 规范写成外层 `<kbd>` 嵌套每个按键的 `<kbd>`，
/// 读屏软件因此能区分「一次输入」与「其中的单个按键」。
pub struct Kbd {
    keys: Vec<Closure<String>>,
    separator: String,
}

impl Kbd {
    pub fn make(key: impl IntoClosure<String>) -> Self {
        Self {
            keys: vec![key.into_closure()],
            separator: "+".to_string(),
        }
    }

    pub fn keys<K: IntoClosure<String>>(keys: impl IntoIterator<Item = K>) -> Self {
        Self {
            keys: keys.into_iter().map(IntoClosure::into_closure).collect(),
            separator: "+".to_string(),
        }
    }

    /// 组合键之间的分隔文字，缺省是 `+`。
    pub fn separator(mut self, separator: impl Into<String>) -> Self {
        self.separator = separator.into();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let keys: Vec<String> = self.keys.iter().map(|key| key.get(ctx)).collect();
        let html = match keys.as_slice() {
            [single] => HtmlKbd::new()
                .class("kxed-kbd")
                .child(Html::text(single))
                .to_html(),
            _ => {
                let mut combo = HtmlKbd::new().class("kxed-kbd-combo");
                for (index, key) in keys.iter().enumerate() {
                    if index > 0 {
                        combo = combo.child(Html::text(&self.separator));
                    }
                    combo = combo.child(HtmlKbd::new().class("kxed-kbd").child(Html::text(key)));
                }
                combo.to_html()
            }
        };
        html.style(display_style())
    }
}

impl SchemaComponent for Kbd {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        self.render_with_context(context)
    }
}

/// 在一段文本里标出搜索词。匹配不区分大小写、按 char 比较，多个词重叠时取最长的那个；
/// 文本与词都经 `Html::text` 转义，高亮不会把记录内容变成 trusted HTML。
pub struct Highlight {
    text: Closure<String>,
    terms: Closure<Vec<String>>,
}

impl Highlight {
    pub fn make(text: impl IntoClosure<String>) -> Self {
        Self {
            text: text.into_closure(),
            terms: Closure::value(Vec::new()),
        }
    }

    /// 要标出的词，通常来自当前的搜索框取值。
    pub fn terms(mut self, terms: impl IntoClosure<Vec<String>>) -> Self {
        self.terms = terms.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        highlight(&self.text.get(ctx), &self.terms.get(ctx))
    }
}

impl SchemaComponent for Highlight {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        self.render_with_context(context)
    }
}

/// `Highlight` 的函数形态，供表格列与自定义组件直接调用。没有命中时只返回转义文本。
pub fn highlight<S: AsRef<str>>(text: &str, terms: &[S]) -> Html {
    let mut needles: Vec<Vec<char>> = terms
        .iter()
        .map(|term| fold(term.as_ref().trim()))
        .filter(|term| !term.is_empty())
        .collect();
    needles.sort_by_key(|needle| std::cmp::Reverse(needle.len()));
    let characters: Vec<char> = text.chars().collect();
    let folded: Vec<char> = characters
        .iter()
        .map(|character| fold_char(*character))
        .collect();
    let mut parts = Vec::new();
    let mut plain = String::new();
    let mut index = 0;
    let mut matched = false;
    while index < characters.len() {
        let hit = needles
            .iter()
            .find(|needle| folded[index..].starts_with(needle))
            .map(Vec::len);
        let Some(length) = hit else {
            plain.push(characters[index]);
            index += 1;
            continue;
        };
        if !plain.is_empty() {
            parts.push(Html::text(&std::mem::take(&mut plain)));
        }
        let segment: String = characters[index..index + length].iter().collect();
        parts.push(
            HtmlMark::new()
                .class("kxed-highlight")
                .child(Html::text(&segment))
                .to_html(),
        );
        index += length;
        matched = true;
    }
    if !plain.is_empty() {
        parts.push(Html::text(&plain));
    }
    let html = Html::fragment(parts);
    if matched {
        html.style(display_style())
    } else {
        html
    }
}

fn fold(text: &str) -> Vec<char> {
    text.chars().map(fold_char).collect()
}

/// 只取小写映射的首个 char：一个 char 折成多个 char 时，按首个比较足以覆盖常见字母，
/// 同时保证折叠前后下标一一对应，高亮范围不会错位。
fn fold_char(character: char) -> char {
    character.to_lowercase().next().unwrap_or(character)
}
