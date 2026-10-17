use std::fmt::{Display, Formatter};

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttributeNameError(String);

impl Display for AttributeNameError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for AttributeNameError {}

/// 按 HTML 规范的属性名字符集拒绝控制字符、空白、`" ' > / =` 与 noncharacter；
/// `/` 会被 tokenizer 当成自闭合标记而截断名称，控制字符不属于空白却同样破坏标签。
pub(crate) fn validate_name(name: &str) -> Result<(), AttributeNameError> {
    if name.is_empty()
        || name.chars().any(|character| {
            character.is_whitespace()
                || character.is_control()
                || is_noncharacter(character)
                || matches!(character, '=' | '>' | '"' | '\'' | '<' | '/')
        })
    {
        Err(AttributeNameError(name.to_string()))
    } else {
        Ok(())
    }
}

fn is_noncharacter(character: char) -> bool {
    let code = u32::from(character);
    (0xFDD0..=0xFDEF).contains(&code) || code & 0xFFFE == 0xFFFE
}

#[cfg(test)]
mod tests {
    use super::validate_name;

    #[test]
    fn rejects_slash_control_and_noncharacter_names() {
        for name in ["a/b", "a\u{0}b", "a\u{7f}", "a\u{fdd0}", "a\u{1fffe}"] {
            assert!(validate_name(name).is_err(), "{name:?}");
        }
        assert!(validate_name("x-on:click.prevent").is_ok());
    }
}
