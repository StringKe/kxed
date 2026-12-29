//! 内置组件写计算出来的 Alpine 指令的入口。已有的其他写法列在 xtask 的 frontend_inline.baseline，只减不增。使用者用公开的 `alpine(...)`，不受这里的限制。

use std::borrow::Cow;

use crate::sdui::AttrBag;

pub(crate) trait Directive: Sized {
    /// `expression` 只能是方法调用或只读表达式，状态改写放进浏览器组件。
    fn directive(self, name: &'static str, expression: impl Into<Cow<'static, str>>) -> Self;
}

impl Directive for AttrBag {
    fn directive(self, name: &'static str, expression: impl Into<Cow<'static, str>>) -> Self {
        let expression = expression.into();
        debug_assert!(!assigns(&expression), "{name}=\"{expression}\" assigns");
        self.attr_cow(name, expression)
    }
}

/// 与 `tools/xtask/src/code_shape/frontend_inline.rs` 的同名判断一致。
fn assigns(expression: &str) -> bool {
    let mut code = String::new();
    let mut quote = None;
    let mut escaped = false;
    for character in expression.chars() {
        match quote {
            Some(_) if escaped => escaped = false,
            Some(_) if character == '\\' => escaped = true,
            Some(open) if character == open => quote = None,
            Some(_) => {}
            None if matches!(character, '\'' | '"') => quote = Some(character),
            None => code.push(character),
        }
    }
    let bytes = code.as_bytes();
    ["++", "--", "$set(", "$theme.set("]
        .iter()
        .any(|token| code.contains(token))
        || bytes.iter().enumerate().any(|(at, byte)| {
            *byte == b'='
                && !matches!(bytes.get(at + 1), Some(b'=' | b'>'))
                && !(at > 0 && matches!(bytes[at - 1], b'=' | b'!' | b'<' | b'>'))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_state_changes_count_as_assignment() {
        for read in [
            "activate(1)",
            "active === 1 ? 0 : -1",
            "a != b && c <= d",
            "f('x = 1')",
        ] {
            assert!(!assigns(read), "{read}");
        }
        for write in [
            "open = !open",
            "n += 1",
            "n++",
            "$set('a', 1)",
            "$theme.set('dark')",
        ] {
            assert!(assigns(write), "{write}");
        }
    }
}
