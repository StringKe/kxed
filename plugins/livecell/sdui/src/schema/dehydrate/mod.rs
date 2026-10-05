//! 提交面转换。field store 是浏览器写入面，提交面是 handler 该看到的值，两者不再是同一份：
//! 字段能声明自己怎么进提交面，也能声明自己根本不进。

mod batch;
#[cfg(test)]
mod tests;

pub use batch::Dehydrator;
pub(crate) use batch::{get_path, set_path};

use super::{Closure, ClosureCtx};
use crate::value::cell_text;

// `dehydrate_state_using` 的闭包返回 JSON 取值，builder 宏在外部 crate 展开时要能写出这个类型。
pub use serde_json::Value;

/// 提交前的文本归一。大小写之外的规范化用 `dehydrate_state_using` 自己写。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextTransform {
    Uppercase,
    Lowercase,
    Titlecase,
}

/// 字段的提交面声明。`saved` 为 `None` 时跟随 `disabled`：
/// disabled 字段在浏览器侧可以被改回可编辑，服务端不收才是真正的边界。
#[derive(Clone, Default)]
pub struct Dehydrate {
    pub saved: Option<Closure<bool>>,
    /// 管线第一步按 `sanitize_html` 白名单清洗，后续步骤与 `state_using` 只看到清洗后的文本。
    pub sanitize_html: bool,
    pub trim: bool,
    pub strip_characters: Vec<char>,
    pub transform: Option<TextTransform>,
    pub state_using: Option<Closure<Value>>,
}

impl Dehydrate {
    /// 先跑声明式管线，再把结果交给 `state_using`。闭包读 `ctx.state()` 拿到的是管线之后的文本，
    /// 读 `ctx.get(path)` 拿到的仍是 store 原值。
    pub fn apply(&self, value: Option<&Value>, ctx: &ClosureCtx<'_>) -> Value {
        let piped = self.pipe(value);
        let Some(state) = &self.state_using else {
            return piped;
        };
        let text = cell_text(Some(&piped));
        state.get(&ctx.for_field(ctx.name(), Some(&text)))
    }

    fn pipe(&self, value: Option<&Value>) -> Value {
        match value {
            None => Value::Null,
            Some(Value::String(text)) => Value::String(self.pipe_text(text)),
            Some(Value::Array(items)) => {
                Value::Array(items.iter().map(|item| self.pipe(Some(item))).collect())
            }
            Some(other) => other.clone(),
        }
    }

    fn pipe_text(&self, text: &str) -> String {
        let sanitized;
        let text = if self.sanitize_html {
            sanitized = crate::sanitize_html(text);
            sanitized.as_str()
        } else {
            text
        };
        let stripped = if self.strip_characters.is_empty() {
            text.to_string()
        } else {
            text.chars()
                .filter(|character| !self.strip_characters.contains(character))
                .collect()
        };
        let trimmed = if self.trim {
            stripped.trim().to_string()
        } else {
            stripped
        };
        match self.transform {
            Some(TextTransform::Uppercase) => trimmed.to_uppercase(),
            Some(TextTransform::Lowercase) => trimmed.to_lowercase(),
            Some(TextTransform::Titlecase) => title_case(&trimmed),
            None => trimmed,
        }
    }
}

/// 按空白分词后每段首字母大写，段内其余字符转小写，与常见姓名归一一致。
fn title_case(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut at_word_start = true;
    for character in text.chars() {
        if character.is_whitespace() {
            at_word_start = true;
            output.push(character);
            continue;
        }
        if at_word_start {
            output.extend(character.to_uppercase());
            at_word_start = false;
        } else {
            output.extend(character.to_lowercase());
        }
    }
    output
}
